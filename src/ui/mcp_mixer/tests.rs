//! v110/MCP-04 pins — `mixer.*` / `chain.*` / `assets.*` (card t_e0c0ad5e).
//!
//! Pins drive the REAL dispatcher (`rpc::dispatch`) — the v107 contract —
//! and read back through the same tools the agent uses (observed-then-ack
//! proof, not mirror poking). Requirement -> pin mapping:
//! ~/.hermes/profiles/ui-designer/cache/scratch/slooper-v110/REQUIREMENTS.md.

use serde_json::json;

use crate::config::Config;
use crate::mcp::testkit::{call, cfg_text, is_error, structured};
use crate::ui::{App, headless_app};

use super::track_armed;

/// The samples folder headless_app builds (contains kick.wav, and IS the
/// one configured rack root).
fn rack_root(app: &App) -> std::path::PathBuf {
    std::path::PathBuf::from(&app.rack[0].path)
}

fn kick_path(app: &App) -> String {
    rack_root(app).join("kick.wav").to_string_lossy().into_owned()
}

// ── R6: registration + declared flags ─────────────────────────────────────

#[test]
fn v110_mcp_table_registered() {
    let names: Vec<(&str, bool, bool)> = crate::mcp::tools::table()
        .iter()
        .map(|t| (t.name, t.read, t.destructive))
        .collect();
    for (name, read, destr) in [
        ("mixer.list", true, false),
        ("mixer.get", true, false),
        ("mixer.set", false, false),
        ("chain.catalog", true, false),
        ("chain.list", true, false),
        ("chain.pick", false, false),
        ("chain.remove", false, true),
        ("assets.list", true, false),
        ("assets.import", false, false),
        ("assets.remove", false, true),
        ("assets.assign", false, false),
    ] {
        let hit = names.iter().find(|(n, ..)| *n == name);
        assert!(hit.is_some(), "{name} must be registered (v110)");
        let (_, r, d) = hit.unwrap();
        assert_eq!(*r, read, "{name}: readOnlyHint flag");
        assert_eq!(*d, destr, "{name}: destructiveHint flag");
    }
}

// ── R1: mixer round-trips on the live app ─────────────────────────────────

#[test]
fn v110_mcp_mixer_roundtrip() {
    let mut app = headless_app("v110mix");
    let s = structured(&mut app, "mixer.set", json!({"track":0,"control":"vol","value":90}));
    assert_eq!(s["row"]["vol"], json!(90), "ack carries the OBSERVED row");
    assert!(s["status"].as_str().unwrap().contains("MCP"), "status echo: {s}");
    let g = structured(&mut app, "mixer.get", json!({"track":0}));
    assert_eq!(g["vol"], json!(90), "get reads the live mirror");
    // The engine echo must be visible to the settings surface too (same
    // underlying seam: config_snapshot).
    let st = structured(&mut app, "settings.get", json!({"name":"trk_vol"}));
    assert_eq!(st["value"][0], json!(90), "snapshot follows the mixer seam");
    // gain + pan over the same path; list shows all three per track.
    structured(&mut app, "mixer.set", json!({"track":2,"control":"gain","value":64}));
    structured(&mut app, "mixer.set", json!({"track":2,"control":"pan","value":100}));
    let l = structured(&mut app, "mixer.list", json!({}));
    assert_eq!(l["tracks"][2]["gain"], json!(64));
    assert_eq!(l["tracks"][2]["pan"], json!(100));
    // Persistence: a discrete agent call lands NOW (unlike a live drag).
    let cfg: Config = serde_json::from_str(&cfg_text()).unwrap();
    assert_eq!(cfg.trk_vol[0], 90, "config file carries the live value");
    assert_eq!(cfg.trk_gain[2], 64, "gain persisted through the seam");
    assert_eq!(cfg.trk_pan[2], 100, "pan persisted through the seam");
}

#[test]
fn v110_mcp_mixer_bad_args() {
    let mut app = headless_app("v110mixbad");
    let before = app.trk_vol.to_vec();
    let before_status = app.status.clone();
    // Unknown track / control / value are all refused with ZERO change.
    for args in [
        json!({"track":99,"control":"vol","value":1}),
        json!({"track":0,"control":"wobble","value":1}),
        json!({"track":0,"control":"vol","value":128}),
        json!({"track":0,"control":"vol","value":"loud"}),
        json!({"control":"vol","value":1}), // track missing
    ] {
        let e = is_error(&mut app, "mixer.set", args.clone());
        assert!(
            e["error"].as_str().is_some_and(|k| k == "out_of_range" || k == "invalid_params"),
            "{args} must refuse structured, got {e}"
        );
    }
    assert_eq!(app.trk_vol.to_vec(), before, "refusals change nothing");
    assert_eq!(app.status, before_status, "refusals do not even echo");
}

#[test]
fn v110_mcp_mixer_color() {
    let mut app = headless_app("v110col");
    let s = structured(&mut app, "mixer.set", json!({"track":1,"control":"color","value":3}));
    assert_eq!(s["row"]["color"], json!(3));
    assert_eq!(app.trk_color[1], Some(3));
    structured(&mut app, "mixer.set", json!({"track":1,"control":"color","value":null}));
    assert_eq!(app.trk_color[1], None, "null resets to the kind colors");
    let e = is_error(&mut app, "mixer.set", json!({"track":1,"control":"color","value":99}));
    assert_eq!(e["error"], "out_of_range");
    assert_eq!(app.trk_color[1], None, "bad index changed nothing");
}

#[test]
fn v110_mcp_mixer_sc_send() {
    let mut app = headless_app("v110sc");
    let s = structured(&mut app, "mixer.set", json!({"track":0,"control":"sc_send","value":[2,5]}));
    assert_eq!(s["row"]["sc_send"], json!([2, 5]));
    assert_eq!(app.sc_send[0], (1u128 << 2) | (1u128 << 5));
    // A track cannot key itself (the GUI chips enforce the same rule).
    let e = is_error(&mut app, "mixer.set", json!({"track":3,"control":"sc_send","value":[3]}));
    assert_eq!(e["error"], "out_of_range");
    assert_eq!(app.sc_send[3], 0, "self-send refused before any write");
    // [] clears (the strip's "none" button); snapshot agrees.
    structured(&mut app, "mixer.set", json!({"track":0,"control":"sc_send","value":[]}));
    assert_eq!(app.sc_send[0], 0);
    let st = structured(&mut app, "settings.get", json!({"name":"sc_send"}));
    assert_eq!(st["value"][0], json!(0));
}

#[test]
fn v110_mcp_mixer_master() {
    let mut app = headless_app("v110mas");
    let s = structured(&mut app, "mixer.set", json!({"control":"master_vol","value":100}));
    assert_eq!(s["master"]["vol"], json!(100));
    assert_eq!(app.master_midi, 100);
    assert!(app.master_dirty, "the dirty flag drives the engine push");
    let l = structured(&mut app, "mixer.list", json!({}));
    assert_eq!(l["master"]["vol"], json!(100));
    let e = is_error(&mut app, "mixer.set", json!({"control":"master_vol","value":128}));
    assert_eq!(e["error"], "out_of_range");
    assert_eq!(app.master_midi, 100, "refusal left the mirror");
    // Same seam the VolMaster binding / settings-apply arm use (extracted
    // v110 home): settings.set must still reach the identical state.
    structured(&mut app, "settings.set", json!({"name":"master_vol","value":115}));
    assert_eq!(app.master_midi, 115, "both surfaces share one home");
}

#[test]
fn v110_mcp_read_only_latch() {
    let mut app = headless_app("v110latch");
    app.mcp_read_only = true;
    let before = app.trk_vol.to_vec();
    for (name, args) in [
        ("mixer.set", json!({"track":0,"control":"vol","value":1})),
        ("chain.pick", json!({"track":0,"plugin":"chorus"})),
        ("chain.remove", json!({"track":0,"slot":0})),
        ("assets.remove", json!({"asset":0})),
        ("assets.import", json!({"path":"nope.wav"})),
        ("assets.assign", json!({"target":"channel","track":0,"asset":0})),
    ] {
        // The latch is TRANSPORT-level (rpc gate, not the tool table):
        // a JSON-RPC -32003 error, the request never reaches execute().
        let r = call(&mut app, name, args);
        assert_eq!(
            r["error"]["code"].as_i64(),
            Some(-32003),
            "{name} under the latch must hit the rpc gate"
        );
    }
    assert_eq!(app.trk_vol.to_vec(), before, "the latch means NOTHING moves");
    // Every registered tool, against a WRITTEN-OUT list of the readers: the
    // gate reads `ToolDef::read`, so taking the expectation from that flag
    // would let a wrong flag through.
    const READERS: [&str; 29] = [
        "core.echo", "settings.list", "settings.get", "windows.list",
        "mixer.list", "mixer.get", "chain.catalog", "chain.list", "assets.list",
        "plugins.list", "plugins.instances", "plugin.describe", "plugin.params",
        "plugin.param.get", "plugin.preset.list", "sampler.map.get",
        "drum.kit.get", "drum.preset.list", "midi.get",
        "transport.get", "project.list", "backend.stats", "clips.list",
        "export.status", "automation.list", "automation.get", "bindings.list",
        "instrument.list", "tempo.sections.list",
    ];
    app.vst_scanned = true; // the catalog readers must not start a plugin scan
    let mut readers = 0;
    for t in crate::mcp::tools::table() {
        let r = call(&mut app, t.name, json!({}));
        if READERS.contains(&t.name) {
            readers += 1;
            assert!(r.get("error").is_none(), "{} only reads, the latch lets it through: {r}", t.name);
        } else {
            assert_eq!(
                r["error"]["code"], -32003,
                "{} must be refused under the latch (a new reader goes in READERS): {r}", t.name
            );
        }
    }
    assert_eq!(readers, READERS.len(), "every listed reader is registered");
    app.mcp_read_only = false;
    // Reads survive the (now-off) latch untouched — sanity that the write
    // refusal above was the latch, not a broken dispatcher.
    let l = structured(&mut app, "mixer.list", json!({}));
    assert!(l["tracks"].is_array());
}

// ── R2: chain tools (script tier; plugin tier = slow) ─────────────────────

#[test]
fn v110_mcp_chain_script_roundtrip() {
    let mut app = headless_app("v110chain");
    let cat = structured(&mut app, "chain.catalog", json!({}));
    let stems: Vec<&str> = cat["scripts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["id"].as_str().unwrap())
        .collect();
    assert!(stems.contains(&"chorus"), "the combo catalog must list chorus: {stems:?}");
    let empty = structured(&mut app, "chain.list", json!({"track":0}));
    assert_eq!(empty["count"], json!(0));

    let pick = structured(&mut app, "chain.pick", json!({"track":0,"plugin":"chorus"}));
    assert_eq!(pick["status"], "added");
    assert_eq!(pick["rows"].as_array().unwrap().len(), 1);
    assert_eq!(pick["rows"][0]["kind"], "script");
    assert_eq!(pick["rows"][0]["id"], "chorus");
    assert_eq!(pick["rows"][0]["status"], "ready");
    assert_eq!(app.fx_rows[0].len(), 1, "the add_fx_script seam ran");

    let l = structured(&mut app, "chain.list", json!({"track":0}));
    assert_eq!(l["count"], json!(1));

    // Bad args first (still zero change).
    // v289: an unknown name is `busy` while the (self-started) plugin scan
    // is in flight, `not_found` only once it has landed — settle first.
    let r = v289_pick_until_settled(&mut app, json!({"track":0,"plugin":"no-such-thing"}), 30);
    assert_eq!(r["result"]["structuredContent"]["error"], "not_found", "{r}");
    let e = is_error(&mut app, "chain.remove", json!({"track":0,"slot":7}));
    assert_eq!(e["error"], "out_of_range");
    assert_eq!(app.fx_rows[0].len(), 1);

    let rm = structured(&mut app, "chain.remove", json!({"track":0,"slot":0}));
    assert_eq!(rm["removed"], "chorus", "the seam's own label echoes");
    assert_eq!(rm["rows"].as_array().unwrap().len(), 0);
    assert_eq!(app.fx_rows[0].len(), 0);
}

#[test]
fn v110_mcp_chain_pick_instrument_refused() {
    let mut app = headless_app("v110instr");
    // A scanned INSTRUMENT sits in the catalog (chain hosts effects only).
    app.vst_scan.push(crate::vsthost::VstEntry {
        path: std::path::PathBuf::from("/fake/synth.vst3"),
        kind: crate::vsthost::VstKind::V3,
        name: "FakeSynth".into(),
        vendor: "test".into(),
        instrument: true,
        plugin_id: None,
        error: None,
    });
    let before = app.fx_rows[0].len();
    let e = is_error(&mut app, "chain.pick", json!({"track":0,"plugin":"/fake/synth.vst3"}));
    assert_eq!(e["error"], "invalid_params");
    assert!(
        e["message"].as_str().is_some_and(|m| m.contains("instrument")),
        "the refusal explains the ♪ route: {e}"
    );
    assert_eq!(app.fx_rows[0].len(), before, "no row may enter for an instrument");
    // Same refusal via the name alias.
    let e2 = is_error(&mut app, "chain.pick", json!({"track":0,"plugin":"FakeSynth"}));
    assert_eq!(e2["error"], "invalid_params");
}

#[test]
fn v110_mcp_chain_slot_insert_shifts_pending() {
    use crate::audio::MAX_LOOPS;
    let mut app = headless_app("v110slot");
    // A hosted slot with a load still in flight (row index registered in
    // vst_pending_gui — the async contract add_fx_plugin establishes).
    let (_tx, rx) = std::sync::mpsc::channel();
    app.fx_rows[0].push(crate::ui::ChainRow::Vst {
        state: None,
        path: "/fake/held.vst3".into(),
        kind: crate::vsthost::VstKind::V3,
        plugin_id: None,
        name: "Held".into(),
        params: Vec::new(),
        entry: None,
        open_rx: Some(rx),
        program: None,
        bypass: false,
        sc_srcs: 0,
    });
    app.vst_pending_gui.push((0, 0));
    // Script into slot 0: the loading row must follow it (shift to 1),
    // else poll_vst_opens would land its entry into the WRONG row.
    let pick = structured(&mut app, "chain.pick", json!({"track":0,"plugin":"chorus","slot":0}));
    assert_eq!(pick["rows"][0]["id"], "chorus");
    assert_eq!(pick["rows"][1]["name"], "Held");
    assert_eq!(app.vst_pending_gui, vec![(0usize, 1usize)], "pending index follows its row");
    // Bad slot (past the post-pick length) refuses with nothing added.
    let e = is_error(
        &mut app,
        "chain.pick",
        json!({"track":0,"plugin":"chorus","slot":MAX_LOOPS as u64 + 9}),
    );
    assert_eq!(e["error"], "out_of_range");
    assert_eq!(app.fx_rows[0].len(), 2);
}

/// Slow tier: a REAL scanned plugin must ride pick -> loading -> ready.
/// dlopen ⇒ excluded from the quick tier (slooper-dev test tiers).
#[test]
#[ignore = "slow-tier: dlopen plugin load"]
fn v110_mcp_chain_pick_plugin_async() {
    let mut app = headless_app("v110plug");
    if !app.vst_scanned && app.vst_scan_rx.is_none() {
        app.vst_rescan();
    }
    // Pump the drain the production frame loop runs (poll_vst_opens).
    for _ in 0..1200 {
        app.poll_vst_opens();
        if app.vst_scanned {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    let pickable: Vec<_> = app
        .vst_scan
        .iter()
        .filter(|e| e.error.is_none() && !e.instrument)
        .cloned()
        .collect();
    let Some(entry) = pickable.into_iter().next() else {
        eprintln!(
            "no scannable effect plugin in this environment (scan note: {:?}) — \
             catalog-only verdict",
            app.vst_note
        );
        let cat = structured(&mut app, "chain.catalog", json!({}));
        assert!(cat["scanned"].as_bool().unwrap(), "the scan itself must complete");
        return;
    };
    let pick = structured(
        &mut app,
        "chain.pick",
        json!({"track":0, "plugin": entry.path.to_string_lossy()}),
    );
    assert_eq!(pick["status"], "loading", "async ack (the UI thread never blocks)");
    let l = structured(&mut app, "chain.list", json!({"track":0}));
    assert_eq!(l["rows"][0]["status"], "loading");
    // Wait for the plugin-thread landing (same drain production pumps).
    let mut ready = false;
    for _ in 0..800 {
        app.poll_vst_opens();
        let l = structured(&mut app, "chain.list", json!({"track":0}));
        if l["rows"][0]["status"] == "ready" {
            ready = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert!(ready, "loading -> ready must land (note: {:?})", app.vst_note);
    let rm = structured(&mut app, "chain.remove", json!({"track":0,"slot":0}));
    assert_eq!(rm["removed"], entry.name, "removal echoes the plugin label");
}

// ── R3/R4: assets rack round-trip, guard, assign ──────────────────────────

#[test]
fn v110_mcp_assets_roundtrip() {
    let mut app = headless_app("v110rack");
    let kick = kick_path(&app);
    let imp = structured(&mut app, "assets.import", json!({"path": kick}));
    assert_eq!(imp["kind"], "asset");
    assert_eq!(imp["name"], "kick");
    assert_eq!(imp["asset_kind"], "audio");
    let id = imp["asset"].as_u64().unwrap();
    let l = structured(&mut app, "assets.list", json!({}));
    assert!(
        l["assets"].as_array().unwrap().iter().any(|a| a["asset"] == json!(id)),
        "imported asset is listed"
    );
    // The rack folder lists the file itself (kind + path are agent-facing;
    // the rack paints STEMS — the list follows the same rule).
    assert!(
        l["racks"][0]["files"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["name"] == "kick" && f["kind"] == "audio"),
        "rack scan lists the file: {}",
        l["racks"][0]["files"]
    );
    // Import is DEDUP (ensure_asset), the source file untouched.
    let again = structured(&mut app, "assets.import", json!({"path": kick}));
    assert_eq!(again["asset"], json!(id), "re-import dedups to the same table id");
    // Bad args.
    let e = is_error(&mut app, "assets.import", json!({"path": "/nope/nada.wav"}));
    assert_eq!(e["error"], "invalid_params");
    let txt = rack_root(&app).join("notes.txt");
    std::fs::write(&txt, "hi").unwrap();
    let e = is_error(&mut app, "assets.import", json!({"path": txt}));
    assert_eq!(e["error"], "invalid_params");
    // Table removal (asset ids remap — the tool says so).
    let rm = structured(&mut app, "assets.remove", json!({"asset": id}));
    assert_eq!(rm["table_removal"], json!(true));
    let l = structured(&mut app, "assets.list", json!({}));
    assert!(
        !l["assets"].as_array().unwrap().iter().any(|a| a["name"] == "kick"),
        "removed asset is gone"
    );
    // Removal by PATH still works INSIDE the rack (file deleted there).
    let wav2 = rack_root(&app).join("two.wav");
    std::fs::copy(rack_root(&app).join("kick.wav"), &wav2).unwrap();
    structured(&mut app, "assets.import", json!({"path": wav2}));
    let rm = structured(&mut app, "assets.remove", json!({"path": wav2}));
    assert_eq!(rm["deleted_file"], json!(wav2));
    assert!(!wav2.exists(), "rack-internal file really left the disk");
    assert!(rack_root(&app).join("kick.wav").exists(), "the fixture survives");
}

#[test]
fn v110_mcp_assets_remove_guard() {
    let mut app = headless_app("v110guard");
    // A foreign WAV in temp (NOT under any rack root): removal must REFUSE
    // and the file must SURVIVE byte-identical (foreign files never mutate).
    let foreign = std::env::temp_dir().join("v110-foreign.wav");
    std::fs::copy(rack_root(&app).join("kick.wav"), &foreign).unwrap();
    let before = std::fs::read(&foreign).unwrap();
    let e = is_error(&mut app, "assets.remove", json!({"path": foreign}));
    assert_eq!(e["error"], "invalid_params");
    assert!(
        e["message"].as_str().unwrap().contains("rack"),
        "the refusal names the rack rule: {e}"
    );
    assert_eq!(std::fs::read(&foreign).unwrap(), before, "foreign file untouched");
    let _ = std::fs::remove_file(&foreign);
    // Unknown asset id: structured out_of_range.
    let e = is_error(&mut app, "assets.remove", json!({"asset": 4242}));
    assert_eq!(e["error"], "out_of_range");
}

#[test]
fn v110_mcp_assets_assign_channel() {
    let mut app = headless_app("v110chan");
    let kick = kick_path(&app);
    let imp = structured(&mut app, "assets.import", json!({"path": kick}));
    let id = imp["asset"].as_u64().unwrap();
    let a = structured(
        &mut app,
        "assets.assign",
        json!({"target":"channel","track":0,"asset":id,"pos":1000,"lane":0}),
    );
    assert_eq!(a["lane"], json!(0));
    let clips = &app.arr.tracks[0].lanes[0].clips;
    assert_eq!(clips.len(), 1, "the lane_row drop contract placed a clip");
    assert_eq!(clips[0].asset, id as u32);
    assert_eq!(clips[0].pos, 1000);
    assert_eq!(app.sel_clips, vec![(0usize, 0usize, 0usize)], "placed clip is selected");
    assert!(a["status"].as_str().unwrap().contains("clip placed"));
    // Bad target / bad asset: refusal with no clip added.
    let e = is_error(&mut app, "assets.assign", json!({"target":"wobble","track":0,"asset":id}));
    assert_eq!(e["error"], "invalid_params");
    let e = is_error(&mut app, "assets.assign", json!({"target":"channel","track":0,"asset":999}));
    assert_eq!(e["error"], "out_of_range");
    assert_eq!(app.arr.tracks[0].lanes[0].clips.len(), 1);
    // Exactly-one-source rule.
    let e = is_error(
        &mut app,
        "assets.assign",
        json!({"target":"channel","track":0,"asset":id,"path":kick}),
    );
    assert_eq!(e["error"], "invalid_params");
}

/// Bind a sampler script synth as a fixture (the same handle type the
/// production bind lands) — then the sampler/keymap/pad assign surfaces.
fn bind_sampler(app: &mut App, t: usize) -> bool {
    if let Some(inst) = app.synth_registry.create_instance("sampler", 48_000.0, &[]) {
        app.track_synth[t] = Some("sampler".into());
        app.track_synth_inst[t] = Some(std::sync::Arc::new(crate::audio::SynthHandle::Script(
            inst,
        )));
        return true;
    }
    false
}

#[test]
fn v110_mcp_assets_assign_sampler_keymap_pad() {
    let mut app = headless_app("v110asg");
    let kick = kick_path(&app);
    let id = structured(&mut app, "assets.import", json!({"path": kick}))["asset"]
        .as_u64()
        .unwrap();
    assert!(bind_sampler(&mut app, 0), "the bundled sampler script must instantiate");

    // target=sampler: the sampler window's drop-zone seam. The LIVE synth
    // param0 is the source of truth (a key-map exists only once one was
    // opened — the legacy single-asset route writes the param + slot 0
    // only if a map exists).
    let a = structured(
        &mut app,
        "assets.assign",
        json!({"target":"sampler","track":0,"asset":id}),
    );
    assert!(a["status"].as_str().unwrap().contains("sampler"));
    assert_eq!(
        a["synth_param0"],
        json!(id as f64),
        "the live sampler param adopted the asset: {a}"
    );

    // target=keymap: the C3 first-layer drop-zone seam.
    let a = structured(
        &mut app,
        "assets.assign",
        json!({"target":"keymap","track":1,"asset":id}),
    );
    // Track 1 has NO synth bound — the seam seeds the map regardless of a
    // bound synth (the drop handler path is identical); the SLOT must exist.
    assert_eq!(a["slots"], json!(1), "first key-map layer created at C3");
    let map = app.sampler_maps[1].clone().expect("map seeded");
    assert_eq!(map.slots[0].root, 48, "the Empty zone creates the C3 layer");

    // target=pad: the pad-row file-drop seam (kit take-put flow).
    let pads = app.kit(0).len();
    assert!(pads > 0, "the default kit has pads");
    let a = structured(
        &mut app,
        "assets.assign",
        json!({"target":"pad","track":0,"pad":0,"asset":id}),
    );
    assert!(a["pad_asset_path"].as_str().unwrap().contains("kick"));
    assert_eq!(app.kit(0)[0].asset_path, kick);
    // Out-of-range pad + unbound-sampler refusal (zero change).
    let e = is_error(&mut app, "assets.assign", json!({"target":"pad","track":0,"pad":pads as u64 + 5,"asset":id}));
    assert_eq!(e["error"], "out_of_range");
    let e = is_error(&mut app, "assets.assign", json!({"target":"sampler","track":3,"asset":id}));
    assert_eq!(e["error"], "wrong_kind", "track 3 has no script synth bound");
    assert!(app.sampler_maps.get(3).map(|m| m.is_none()).unwrap_or(true));
}

#[test]
fn v115_mcp_reloc_remaps_targets() {
    let mut app = headless_app("v115reloc");
    // A loading row sits at 0 with routing already aimed at it.
    let (_tx, rx) = std::sync::mpsc::channel();
    app.fx_rows[0].push(crate::ui::ChainRow::Vst {
        state: None,
        path: "/fake/held.vst3".into(),
        kind: crate::vsthost::VstKind::V3,
        plugin_id: None,
        name: "Held".into(),
        params: Vec::new(),
        entry: None,
        open_rx: Some(rx),
        program: None,
        bypass: false,
        sc_srcs: 0,
    });
    app.vst_pending_gui.push((0, 0));
    let dir = std::env::temp_dir().join("sp-uity-v115reloc").join("auto");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("c.slauto");
    let a = crate::automation::Automation {
        target: "fx:0:1".into(),
        len_samples: 4096,
        nodes: vec![
            crate::automation::Node { t: 0, v: 0.5, c: 0.0 },
            crate::automation::Node { t: 4096, v: 0.5, c: 0.0 },
        ],
    };
    std::fs::write(&path, a.to_json().unwrap()).unwrap();
    let id = app.assets.len() as u32;
    app.assets.push(crate::assets::Asset::automation_asset(
        id,
        "c".into(),
        path,
        std::sync::Arc::new(a),
        false,
    ));
    app.arr.insert(0, 0, crate::arrange::Clip::new(id, 0));
    app.value_binds.push(crate::config::ValueBind {
        target: "fx:0:1".into(),
        track: 0,
        bind: crate::midi::MidiBind { ty: 1, ch: 0, d1: 7 },
        kind: 0,
        lo: 0,
        hi: 127,
    });
    // Insert a script at slot 0: the loading row AND its routing shift to 1.
    let pick = structured(&mut app, "chain.pick", json!({"track": 0, "plugin": "chorus", "slot": 0}));
    assert_eq!(pick["rows"][0]["id"], "chorus");
    assert_eq!(pick["rows"][1]["name"], "Held");
    assert_eq!(app.vst_pending_gui, vec![(0usize, 1usize)], "v110 contract preserved via the shared seam");
    assert_eq!(app.assets[id as usize].automation.as_ref().unwrap().target, "fx:1:1", "curve follows");
    assert_eq!(app.value_binds[0].target, "fx:1:1", "binding follows");
    // A slot past the end is refused with nothing added.
    let bad = json!({"track": 0, "plugin": "chorus", "slot": crate::audio::MAX_LOOPS as u64 + 9});
    assert_eq!(is_error(&mut app, "chain.pick", bad)["error"], "out_of_range");
    assert_eq!(app.fx_rows[0].len(), 2);
    // And chain.remove on this track rides the same seam end-to-end.
    let rm = structured(&mut app, "chain.remove", json!({"track": 0, "slot": 0}));
    assert_eq!(rm["removed"], "chorus");
    assert_eq!(app.assets[id as usize].automation.as_ref().unwrap().target, "fx:0:1", "shift back down");
    assert_eq!(app.value_binds[0].target, "fx:0:1");
    assert_eq!(app.vst_pending_gui, vec![(0usize, 0usize)]);
}

// ── v197 (MIX-RT-2): mixer.set `route` — destination sets over the seam ──

#[test]
fn v197_mcp_mixer_route() {
    let mut app = headless_app("v197mcp");
    // R9: set + read-back. ["master", 2] rides the SAME seam the popup
    // uses (v186 `set_track_route`): mirror AND engine atomics move.
    let s = structured(&mut app, "mixer.set", json!({"track":0,"control":"route","value":["master",2]}));
    assert_eq!(s["row"]["route_master"], json!(true));
    assert_eq!(s["row"]["route_tracks"], json!([2]));
    assert_eq!(app.trk_route[0], 1u128 << 2);
    assert!(app.trk_route_master[0]);
    assert_eq!(app.backend.engine.track_route(0), 1u128 << 2, "the seam pushes to the engine");
    assert!(app.backend.engine.track_route_master(0));
    // The internal MASTER_DEST token (255) is accepted like "master".
    structured(&mut app, "mixer.set", json!({"track":1,"control":"route","value":[255]}));
    assert!(app.trk_route_master[1] && app.trk_route[1] == 0);
    // Buses-only is a SUPPORTED persisted state (§ 7)...
    structured(&mut app, "mixer.set", json!({"track":0,"control":"route","value":[2]}));
    assert_eq!(app.trk_route[0], 1u128 << 2);
    assert!(!app.trk_route_master[0], "master off + bus stays off");
    // ...and v254 (§ 7 amendment, card t_a990da43): the empty array is
    // NOWHERE — legal, silent, persisted (pre-v254 it normalized to
    // master-only, "never silent").
    let s = structured(&mut app, "mixer.set", json!({"track":0,"control":"route","value":[]}));
    assert_eq!(s["row"]["route_master"], json!(false), "v254: [] = nowhere");
    assert_eq!(s["row"]["route_tracks"], json!([]));
    assert!(!app.trk_route_master[0] && app.trk_route[0] == 0, "mirror stores nowhere");
    assert!(
        !app.backend.engine.track_route_master(0) && app.backend.engine.track_route(0) == 0,
        "the seam stores nowhere — no re-arming normalization"
    );
    // Freely reversible through the same seam:
    structured(&mut app, "mixer.set", json!({"track":0,"control":"route","value":[255]}));
    assert!(app.trk_route_master[0], "master restored via the same seam");
    // Refusals change nothing: self, out-of-range, cycle (§ 6.2 edit-time).
    let e = is_error(&mut app, "mixer.set", json!({"track":3,"control":"route","value":[3]}));
    assert_eq!(e["error"], "out_of_range");
    assert_eq!(app.trk_route[3], 0, "self-dest refused before any write");
    let e = is_error(&mut app, "mixer.set", json!({"track":3,"control":"route","value":[999]}));
    assert_eq!(e["error"], "out_of_range");
    structured(&mut app, "mixer.set", json!({"track":4,"control":"route","value":[3]}));
    let e = is_error(&mut app, "mixer.set", json!({"track":3,"control":"route","value":[4]}));
    assert_eq!(e["error"], "invalid_params", "a cycle-closing edge is an invalid edit");
    assert_eq!(app.trk_route[3], 0, "the cycle edge changed nothing");
    // R9 readback through the shared row surface (mixer.get returns the
    // row FLAT — mixer_row is the response body itself).
    let g = structured(&mut app, "mixer.get", json!({"track":4}));
    assert_eq!(g["route_tracks"], json!([3]));
    assert_eq!(g["route_master"], json!(false));
}

// ── v289: the plugin scan never depends on a window being open ───────────
//
// Card t_8174c3d6: on a fresh boot `chain.pick {plugin:"MVerb"}` answered
// not_found until something opened the MIXER CHAIN window, because the
// scan started only from that window's paint body. Pins drive the REAL
// dispatcher on a fresh headless app that never opens a chain window.

/// The committed CLAP fixture (platform-shaped; both committed binaries)
/// copied into a one-file scan folder (chained single-component joins).
fn v289_scan_folder(tag: &str) -> std::path::PathBuf {
    let src = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("v270")
        .join(if cfg!(windows) { "v270-slow-win.clap" } else { "v270-slow.clap" });
    let dir = std::env::temp_dir().join(format!("sp-v289-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(&src, dir.join("v289fx.clap")).unwrap();
    dir
}

/// Retry a chain.pick through the `busy` answer (the documented retry
/// contract) for up to `secs`; returns the final dispatcher envelope.
fn v289_pick_until_settled(app: &mut App, args: serde_json::Value, secs: u64) -> serde_json::Value {
    let t0 = std::time::Instant::now();
    loop {
        let r = call(app, "chain.pick", args.clone());
        let busy = r["result"]["structuredContent"]["error"] == "busy";
        if !busy || t0.elapsed() >= std::time::Duration::from_secs(secs) {
            return r;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

/// v310 (card t_5a939624): chain.pick by NAME with several DISTINCT copies
/// resolves deterministically (first scan root wins) and ECHOES the rule +
/// the chosen/other paths. Pre-fix: `invalid_params` "matches 2 plugins".
#[test]
fn v310_chain_pick_ambiguous_name_first_wins_echoed() {
    let mut app = headless_app("v310pick");
    let a = v289_scan_folder("v310a");
    let b = v289_scan_folder("v310b");
    app.vst_dirs = vec![a.to_string_lossy().into_owned(), b.to_string_lossy().into_owned()];
    let t0 = std::time::Instant::now();
    loop {
        let c = structured(&mut app, "chain.catalog", json!({}));
        if c["scanning"] == json!(false) && c["scanned"] == json!(true) {
            break;
        }
        assert!(t0.elapsed().as_secs() < 60, "scan never landed");
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let cat = structured(&mut app, "chain.catalog", json!({}));
    let rows: Vec<&serde_json::Value> = cat["plugins"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| p["id"].as_str().is_some_and(|i| i.contains("v289fx")))
        .collect();
    assert_eq!(rows.len(), 2, "two distinct copies stay listed: {cat}");
    let name = rows[0]["name"].as_str().unwrap().to_string();
    assert_eq!(rows[1]["name"], json!(name), "same plugin name on both copies");
    let ids: Vec<String> = rows.iter().map(|r| r["id"].as_str().unwrap().to_string()).collect();
    let pick = structured(&mut app, "chain.pick", json!({"track":0,"plugin":name}));
    assert_eq!(pick["status"], "loading", "{pick}");
    assert_eq!(pick["name_match"]["chosen"], json!(ids[0]), "first scan root wins: {pick}");
    assert_eq!(pick["name_match"]["others"], json!([ids[1].clone()]), "{pick}");
    assert!(pick["name_match"]["rule"].as_str().is_some_and(|r| r.contains("first")), "{pick}");
    // Exact path id still addresses the second copy, with no ambiguity echo.
    let pick2 = structured(&mut app, "chain.pick", json!({"track":0,"plugin":ids[1].clone()}));
    assert!(pick2.get("name_match").is_none(), "{pick2}");
    let _ = std::fs::remove_dir_all(&a);
    let _ = std::fs::remove_dir_all(&b);
}

/// AC1+AC3: no window ever opened -> chain.catalog starts the scan itself
/// and reports its true state, then the scanned plugin resolves in
/// chain.pick. Pre-fix: scanned:false/plugins:[] forever, pick not_found.
#[test]
fn v289_catalog_starts_scan_without_a_window() {
    let mut app = headless_app("v289cat");
    let dir = v289_scan_folder("cat");
    app.vst_dirs = vec![dir.to_string_lossy().into_owned()];
    assert!(app.fx_window.is_none(), "fixture: no chain window ever opened");
    assert!(!app.vst_scanned && app.vst_scan_rx.is_none(), "fresh boot: nothing scanned");

    let first = structured(&mut app, "chain.catalog", json!({}));
    assert!(
        first["scanning"] == json!(true) || first["scanned"] == json!(true),
        "the catalog call itself must start the scan: {first}"
    );
    if first["scanning"] == json!(true) {
        let note = first["scan_note"].as_str().unwrap_or("");
        assert!(note.contains("scanning"), "scan_note reports scan state, not a status echo: {note}");
    }
    // Poll the catalog like an agent would (each call drains the scan).
    let t0 = std::time::Instant::now();
    let mut cat = first;
    while cat["scanned"] != json!(true) && t0.elapsed() < std::time::Duration::from_secs(30) {
        std::thread::sleep(std::time::Duration::from_millis(100));
        cat = structured(&mut app, "chain.catalog", json!({}));
    }
    assert_eq!(cat["scanned"], json!(true), "scan must land with no window: {cat}");
    assert_eq!(cat["scanning"], json!(false));
    assert!(cat["count"].as_u64().unwrap_or(0) >= 1, "count reports ready plugins: {cat}");
    assert!(
        cat["scan_note"].as_str().is_some_and(|n| n.contains("scan complete")),
        "scan_note is the true state: {cat}"
    );
    assert!(app.fx_window.is_none(), "still no window opened by the agent path");
    let _ = std::fs::remove_dir_all(&dir);
}

/// AC1+AC3: chain.pick of an installed plugin as the VERY FIRST call on a
/// fresh boot (no catalog read, no window) kicks the scan and resolves —
/// `busy` (retryable) is the only transient answer, never `not_found`.
#[test]
fn v289_pick_first_call_resolves_installed_plugin() {
    let mut app = headless_app("v289pick");
    let dir = v289_scan_folder("pick");
    app.vst_dirs = vec![dir.to_string_lossy().into_owned()];
    assert!(app.fx_window.is_none());
    let path = dir.join("v289fx.clap").to_string_lossy().into_owned();
    let r = v289_pick_until_settled(&mut app, json!({"track":0,"plugin":path}), 30);
    let sc = &r["result"]["structuredContent"];
    assert_ne!(
        sc["error"], "not_found",
        "an installed plugin must never be not_found on a fresh boot: {r}"
    );
    assert_ne!(r["result"]["isError"].as_bool(), Some(true), "pick must succeed: {r}");
    assert_eq!(sc["status"], "loading", "pick resolved through the scan: {r}");
    assert_eq!(app.fx_rows[0].len(), 1, "the row entered via the add_fx_plugin seam");
    assert!(app.fx_window.is_none(), "no chain window was needed");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A genuinely UNKNOWN name stays not_found once the scan has landed (the
/// busy answer is only for a scan still in flight).
#[test]
fn v289_unknown_plugin_is_not_found_after_scan_lands() {
    let mut app = headless_app("v289unk");
    app.vst_dirs = Vec::new();
    let r = v289_pick_until_settled(&mut app, json!({"track":0,"plugin":"NoSuchPlugin289"}), 30);
    assert_eq!(r["result"]["structuredContent"]["error"], "not_found", "{r}");
    assert_eq!(app.fx_rows[0].len(), 0);
}

// ── v292 (card t_45065e92): the strip GATES — solo / mute / record-arm ───
//
// Pins drive the REAL dispatcher and read back through the same tools the
// agent uses (observed-then-ack). Requirement -> pin map:
// ~/.hermes/cache/scratch/slooper-v292/REQUIREMENTS.md. The headless engine
// runs NULL audio: the solo/mute atomics and the MIDI recorder mirror are
// directly observable; the Cmd queue (audio-take arming) never drains, so
// the audio arm's engine flag is manager-side by contract (pinned via the
// SYNCHRONOUS halves: transport + recording exemption + the seam's echo).

/// A fresh project folder under the sandbox temp root (chained single-
/// component joins — the mixed-separator rule).
fn v292_proj_dir(app: &mut App, tag: &str) -> std::path::PathBuf {
    let p = std::env::temp_dir().join(format!("sp-v292-{tag}")).join("projs");
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    app.project_dir = p.display().to_string();
    p
}

/// R1: every row carries the three gates as booleans, fresh = all off, and
/// the ack re-reads the SAME getter the read tools use.
#[test]
fn v292_mcp_gate_row_shape() {
    let mut app = headless_app("v292shape");
    let l = structured(&mut app, "mixer.list", json!({}));
    let row = &l["tracks"][0];
    for k in ["mute", "solo", "arm"] {
        assert!(
            row.get(k).is_some_and(|v| v.is_boolean()),
            "row must carry {k} as a bool: {row}"
        );
        assert_eq!(row[k], json!(false), "fresh app: {k} defaults false");
    }
    let g = structured(&mut app, "mixer.get", json!({"track": 1}));
    for k in ["mute", "solo", "arm"] {
        assert!(g.get(k).is_some_and(|v| v.is_boolean()), "get row carries {k}: {g}");
        assert_eq!(g[k], json!(false));
    }
    // Observed-then-ack: a flip through set is visible in the next list,
    // per track (the gates never bleed across tracks).
    structured(&mut app, "mixer.set", json!({"track": 0, "control": "solo", "value": true}));
    let l2 = structured(&mut app, "mixer.list", json!({}));
    assert_eq!(l2["tracks"][0]["solo"], json!(true));
    assert_eq!(l2["tracks"][1]["solo"], json!(false));
}

/// R2: `solo` rides the v215 engine seam — additive multi-solo, the engine
/// atomic is the source of truth, later reads agree.
#[test]
fn v292_mcp_solo_roundtrip() {
    let mut app = headless_app("v292solo");
    let s = structured(&mut app, "mixer.set", json!({"track": 0, "control": "solo", "value": true}));
    assert_eq!(s["row"]["solo"], json!(true), "ack carries the OBSERVED row");
    assert!(app.backend.engine.track_solo(0), "the v215 atomic really flipped");
    assert!(app.backend.engine.solo_active(), "the solo filter is on");
    assert!(s["status"].as_str().unwrap().contains("MCP"), "status echo: {s}");
    // Additive multi-solo (v215): a second solo does NOT clear the first.
    structured(&mut app, "mixer.set", json!({"track": 2, "control": "solo", "value": true}));
    assert!(app.backend.engine.track_solo(0) && app.backend.engine.track_solo(2));
    let l = structured(&mut app, "mixer.list", json!({}));
    assert_eq!(l["tracks"][0]["solo"], json!(true));
    assert_eq!(l["tracks"][2]["solo"], json!(true));
    assert_eq!(l["tracks"][1]["solo"], json!(false));
    // Unsolo one — the other stays soloed.
    structured(&mut app, "mixer.set", json!({"track": 0, "control": "solo", "value": false}));
    assert!(!app.backend.engine.track_solo(0) && app.backend.engine.track_solo(2));
    assert_eq!(structured(&mut app, "mixer.get", json!({"track": 0}))["solo"], json!(false));
    assert_eq!(structured(&mut app, "mixer.get", json!({"track": 2}))["solo"], json!(true));
}

/// R3: `mute` is the track_on INVERSE and rides the setter the manager's
/// ToggleTrackOn/SetTrackOn dispatch to (direct atomic = same write,
/// synchronous and headless-observable — the v215 solo lesson).
#[test]
fn v292_mcp_mute_roundtrip() {
    let mut app = headless_app("v292mute");
    assert!(app.backend.engine.track_on(0), "fresh track is unmuted");
    let s = structured(&mut app, "mixer.set", json!({"track": 0, "control": "mute", "value": true}));
    assert_eq!(s["row"]["mute"], json!(true), "mute = the track_on inverse");
    assert!(!app.backend.engine.track_on(0), "the engine atomic really flipped");
    assert!(s["status"].as_str().unwrap().contains("MCP"), "status echo: {s}");
    let l = structured(&mut app, "mixer.list", json!({}));
    assert_eq!(l["tracks"][0]["mute"], json!(true));
    assert_eq!(l["tracks"][1]["mute"], json!(false), "per-track");
    structured(&mut app, "mixer.set", json!({"track": 0, "control": "mute", "value": false}));
    assert!(app.backend.engine.track_on(0));
    assert_eq!(structured(&mut app, "mixer.get", json!({"track": 0}))["mute"], json!(false));
}

/// R4 (synchronous tier): the REC/STOP twin over the MIDI source — arming
/// rolls the transport (v169), the ack OBSERVES the armed state, and the
/// stop half disarms + commits + ends the pass (v203).
#[test]
fn v292_mcp_arm_midi_source_rolls() {
    let mut app = headless_app("v292armmidi");
    // Tick ONLY the MIDI source: toggle_midi_rec arms the App mirror + the
    // engine flag + the transport in one synchronous step.
    app.rec_src[0].audio = false;
    app.rec_src[0].midi = true;
    let s = structured(&mut app, "mixer.set", json!({"track": 0, "control": "arm", "value": true}));
    assert_eq!(s["row"]["arm"], json!(true), "MIDI arming is synchronous — the ack observes it");
    assert!(app.midi_rec[0].armed, "the recorder armed through the button seam");
    assert!(app.backend.engine.transport_on(), "v169: recording means playback");
    assert!(
        s["status"].as_str().unwrap().contains("recording"),
        "the seam's own echo gets the last word: {}",
        s["status"]
    );
    assert!(s.get("note").is_none(), "MIDI-only arming has no async audio flag to wait for");
    // STOP half: disarm + commit + the transport ends.
    let st = structured(&mut app, "mixer.set", json!({"track": 0, "control": "arm", "value": false}));
    assert_eq!(st["row"]["arm"], json!(false));
    assert!(!app.midi_rec[0].armed, "the take committed/disarmed");
    assert!(!app.backend.engine.transport_on(), "recording stop ENDS the pass (v203)");
    assert!(st["status"].as_str().unwrap().contains("stopped"), "{}", st["status"]);
}

/// R4 (default sources): the sandbox default ticks AUDIO — arming rolls the
/// transport and publishes the RT end-park exemption (v203) SYNCHRONOUSLY;
/// the engine's rec flag lands on the audio manager thread (Cmd drain), so
/// the ack carries the async note instead of a settled arm field. The NULL
/// backend never drains the queue — the synchronous halves are the pin.
#[test]
fn v292_mcp_arm_default_sources_start_transport() {
    let mut app = headless_app("v292armdef");
    assert!(app.rec_src[0].audio, "fixture: the default source tick is audio");
    let s = structured(&mut app, "mixer.set", json!({"track": 0, "control": "arm", "value": true}));
    assert!(app.backend.engine.transport_on(), "v169: the arm rolls the transport");
    assert!(app.backend.engine.recording(), "the RT end-park exemption is published first (v203)");
    assert!(s["status"].as_str().unwrap().contains("recording"), "button echo: {}", s["status"]);
    assert!(
        s["note"].as_str().is_some_and(|n| n.contains("manager thread")),
        "the audio-take flag is manager-side — the ack says so: {s}"
    );
}

/// R4 guards: SET semantics over the TOGGLE seam + the seam's own refusal.
#[test]
fn v292_mcp_arm_guards() {
    let mut app = headless_app("v292armguard");
    app.rec_src[1].audio = false;
    app.rec_src[1].midi = true;
    // (a) arm=true fires once; a SECOND arm=true is a NO-OP — it must not
    // stop what it just started (the toggle seam's trap).
    let s1 = structured(&mut app, "mixer.set", json!({"track": 1, "control": "arm", "value": true}));
    assert_eq!(s1["row"]["arm"], json!(true));
    let s2 = structured(&mut app, "mixer.set", json!({"track": 1, "control": "arm", "value": true}));
    assert_eq!(s2["row"]["arm"], json!(true), "still armed");
    assert!(
        s2["status"].as_str().unwrap().contains("already recording"),
        "the no-op says so: {}",
        s2["status"]
    );
    // (b) arm=false on an UNARMED track is a no-op — nothing starts, and
    // the armed track's recording keeps rolling.
    let s3 = structured(&mut app, "mixer.set", json!({"track": 2, "control": "arm", "value": false}));
    assert!(
        s3["status"].as_str().unwrap().contains("not recording"),
        "the unarmed no-op says so: {}",
        s3["status"]
    );
    assert_eq!(s3["row"]["arm"], json!(false));
    assert!(app.midi_rec[1].armed, "the no-op left track 2's recording rolling");
    // (c) a track with NO ticked source refuses via the seam's own echo.
    let src3 = &mut app.rec_src[3];
    src3.audio = false;
    src3.preview = false;
    src3.midi = false;
    src3.auto = false;
    let s4 = structured(&mut app, "mixer.set", json!({"track": 3, "control": "arm", "value": true}));
    assert_eq!(s4["row"]["arm"], json!(false), "nothing armed");
    assert!(
        s4["status"].as_str().unwrap().contains("tick a source"),
        "the seam's refusal is the answer: {}",
        s4["status"]
    );
    // Leave no transport rolling.
    structured(&mut app, "mixer.set", json!({"track": 1, "control": "arm", "value": false}));
    assert!(!app.backend.engine.transport_on());
}

/// R5: refusals change NOTHING — non-boolean values and bad tracks leave
/// every gate mirror and the status untouched (the v110 contract).
#[test]
fn v292_mcp_gate_bad_args() {
    let mut app = headless_app("v292bad");
    let snap = |app: &App| -> (Vec<bool>, Vec<bool>, Vec<bool>, String) {
        (
            (0..app.n_tracks).map(|t| app.backend.engine.track_on(t)).collect(),
            (0..app.n_tracks).map(|t| app.backend.engine.track_solo(t)).collect(),
            (0..app.n_tracks).map(|t| track_armed(app, t)).collect(),
            app.status.clone(),
        )
    };
    let before = snap(&app);
    for (control, value) in [
        ("solo", json!("yes")),
        ("solo", json!(1)),
        ("solo", json!(null)),
        ("mute", json!("true")),
        ("mute", json!(0)),
        ("mute", json!([false])),
        ("arm", json!("on")),
        ("arm", json!(1)),
        ("arm", json!({})),
    ] {
        let e = is_error(
            &mut app,
            "mixer.set",
            json!({"track": 0, "control": control, "value": value}),
        );
        assert_eq!(e["error"], json!("invalid_params"), "{control} {value}: {e}");
    }
    for control in ["solo", "mute", "arm"] {
        let e = is_error(
            &mut app,
            "mixer.set",
            json!({"track": 99, "control": control, "value": true}),
        );
        assert_eq!(e["error"], json!("out_of_range"), "{control} bad track: {e}");
    }
    // A missing value is refused by the tool's own front door.
    let e = is_error(&mut app, "mixer.set", json!({"track": 0, "control": "solo"}));
    assert_eq!(e["error"], json!("invalid_params"));
    let e = is_error(&mut app, "mixer.set", json!({"track": 0, "control": "gates", "value": true}));
    assert_eq!(e["error"], json!("invalid_params"));
    assert!(
        e["message"].as_str().unwrap().contains("solo"),
        "the unknown-control list names the new gates: {e}"
    );
    assert_eq!(snap(&app), before, "refusals move nothing and echo nothing");
}

/// R6: the read-only latch is transport-level — every new gate control is
/// refused with -32003 (execute() never runs); reads survive.
#[test]
fn v292_mcp_gate_read_only_latch() {
    let mut app = headless_app("v292gatelatch");
    app.mcp_read_only = true;
    for (control, value) in [
        ("solo", json!(true)),
        ("mute", json!(true)),
        ("arm", json!(true)),
    ] {
        let r = call(
            &mut app,
            "mixer.set",
            json!({"track": 0, "control": control, "value": value}),
        );
        assert_eq!(
            r["error"]["code"].as_i64(),
            Some(-32003),
            "{control} under the latch must hit the rpc gate"
        );
    }
    assert!(
        !app.backend.engine.track_solo(0) && app.backend.engine.track_on(0) && !track_armed(&app, 0),
        "the latch means NOTHING moves"
    );
    structured(&mut app, "mixer.list", json!({}));
    structured(&mut app, "mixer.get", json!({"track": 0}));
    app.mcp_read_only = false;
}

/// R7: the gates ride the PROJECT save — build_project reads the engine
/// atomics, so the saved file carries them, and the load's mixer slice
/// restores solo through the same direct seam (track_on restores via
/// Cmd::SetTrackOn — manager-side, like the GUI's load).
#[test]
fn v292_mcp_gates_persist_project() {
    let mut app = headless_app("v292persist");
    let dir = v292_proj_dir(&mut app, "persist");
    structured(&mut app, "mixer.set", json!({"track": 0, "control": "solo", "value": true}));
    structured(&mut app, "mixer.set", json!({"track": 1, "control": "mute", "value": true}));
    let s = structured(&mut app, "project.save", json!({"name": "v292gates"}));
    let path = std::path::PathBuf::from(s["path"].as_str().unwrap());
    let pr = crate::project::load(&path).expect("the saved project reads back");
    assert!(pr.tracks[0].solo, "solo rides the project save (v215 contract)");
    assert!(!pr.tracks[1].on, "mute (the track_on inverse) rides the save too");
    assert!(pr.tracks[0].on, "untouched tracks keep their state");
    // Diverge, then load back: the mixer slice restores solo directly.
    structured(&mut app, "mixer.set", json!({"track": 0, "control": "solo", "value": false}));
    structured(&mut app, "project.load", json!({"name": "v292gates"}));
    assert_eq!(
        structured(&mut app, "mixer.get", json!({"track": 0}))["solo"],
        json!(true),
        "solo restored through the load seam"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

// ── v313 (card t_5dfd74f9): chain.* addresses the MASTER OUT chain ────────

/// chain.list/pick/remove accept track:"master": the SAME ack/observed-echo
/// contract as a track chain, riding the master row table + its persist seam.
#[test]
fn v313_chain_master_roundtrip_list_pick_remove() {
    let mut app = headless_app("v313rt");
    let empty = structured(&mut app, "chain.list", json!({"track":"master"}));
    assert_eq!(empty["track"], json!("master"), "the echo names the address: {empty}");
    assert_eq!(empty["count"], json!(0));

    let pick = structured(&mut app, "chain.pick", json!({"track":"master","plugin":"chorus"}));
    assert_eq!(pick["track"], json!("master"), "{pick}");
    assert_eq!(pick["status"], "added", "{pick}");
    assert_eq!(pick["rows"][0]["id"], "chorus");
    assert_eq!(pick["rows"][0]["status"], "ready");
    assert_eq!(app.master_fx_rows.len(), 1, "the master add seam ran");
    assert!(app.fx_rows.iter().all(|r| r.is_empty()), "no TRACK chain was touched");
    assert!(
        pick["status_line"].as_str().is_some_and(|s| s.contains("MASTER chain")),
        "the GUI echo rides along: {pick}"
    );
    let cfg: Config = serde_json::from_str(&cfg_text()).unwrap();
    assert_eq!(cfg.master_chain.len(), 1, "master chain persisted on pick");

    let l = structured(&mut app, "chain.list", json!({"track":"master"}));
    assert_eq!(l["count"], json!(1));
    assert_eq!(l["rows"][0]["kind"], "script");
    let t0 = structured(&mut app, "chain.list", json!({"track":0}));
    assert_eq!(t0["count"], json!(0), "master rows never leak into track 0: {t0}");
    assert_eq!(t0["track"], json!(0), "integer addresses echo as integers");

    let e = is_error(&mut app, "chain.remove", json!({"track":"master","slot":5}));
    assert_eq!(e["error"], "out_of_range");
    assert!(e["message"].as_str().is_some_and(|m| m.contains("MASTER OUT")), "{e}");
    assert_eq!(app.master_fx_rows.len(), 1, "refusal changed nothing");

    let rm = structured(&mut app, "chain.remove", json!({"track":"master","slot":0}));
    assert_eq!(rm["track"], json!("master"));
    assert_eq!(rm["removed"], "chorus");
    assert_eq!(rm["rows"].as_array().unwrap().len(), 0);
    assert!(app.master_fx_rows.is_empty());
    let cfg: Config = serde_json::from_str(&cfg_text()).unwrap();
    assert!(cfg.master_chain.is_empty(), "removal persisted");
}

/// `slot` relocation works on the master table (insert semantics, order
/// observed through the echoed rows).
#[test]
fn v313_chain_master_pick_slot_relocates() {
    let mut app = headless_app("v313slot");
    structured(&mut app, "chain.pick", json!({"track":"master","plugin":"chorus"}));
    structured(&mut app, "chain.pick", json!({"track":"master","plugin":"parametric_eq"}));
    let p = structured(
        &mut app,
        "chain.pick",
        json!({"track":"master","plugin":"flanger","slot":0}),
    );
    let ids: Vec<&str> =
        p["rows"].as_array().unwrap().iter().map(|r| r["id"].as_str().unwrap()).collect();
    assert_eq!(ids, vec!["flanger", "chorus", "parametric_eq"], "{p}");
    let e = is_error(&mut app, "chain.pick", json!({"track":"master","plugin":"chorus","slot":9}));
    assert_eq!(e["error"], "out_of_range");
    assert_eq!(app.master_fx_rows.len(), 3);
}

/// The master bus is script-only (v272): a plugin needle is refused up
/// front with wrong_kind naming the supported route, nothing added.
#[test]
fn v313_chain_master_refuses_plugin_naming_the_route() {
    let mut app = headless_app("v313plug");
    app.vst_scan.push(crate::vsthost::VstEntry {
        path: std::path::PathBuf::from("/fake/fx.vst3"),
        kind: crate::vsthost::VstKind::V3,
        name: "FakeFx".into(),
        vendor: "test".into(),
        instrument: false,
        plugin_id: None,
        error: None,
    });
    let e = is_error(&mut app, "chain.pick", json!({"track":"master","plugin":"FakeFx"}));
    assert_eq!(e["error"], "wrong_kind", "{e}");
    let m = e["message"].as_str().unwrap();
    assert!(m.contains("MASTER OUT") && m.contains("script") && m.contains("track chain"), "{m}");
    assert!(app.master_fx_rows.is_empty());
}

/// Refusals name the supported address; track chains are unchanged.
#[test]
fn v313_chain_address_refusals_name_master() {
    let mut app = headless_app("v313ref");
    let n = app.n_tracks;
    let e = is_error(&mut app, "chain.list", json!({"track": n}));
    assert_eq!(e["error"], "out_of_range");
    assert!(e["message"].as_str().is_some_and(|m| m.contains("\"master\"")), "{e}");
    for bad in [json!({"track":"mastr"}), json!({"track":-1}), json!({}), json!({"track":true})] {
        let e = is_error(&mut app, "chain.list", bad.clone());
        assert_eq!(e["error"], "invalid_params", "{bad}: {e}");
        assert!(e["message"].as_str().is_some_and(|m| m.contains("master")), "{bad}: {e}");
    }
    let ok = structured(&mut app, "chain.list", json!({"track":"Master"}));
    assert_eq!(ok["track"], json!("master"));
    let pick = structured(&mut app, "chain.pick", json!({"track":1,"plugin":"chorus"}));
    assert_eq!(pick["track"], json!(1));
    assert_eq!(app.fx_rows[1].len(), 1);
    assert!(app.master_fx_rows.is_empty());
}

/// Docs pin: docs/MCP.md's chain.* section documents the master address.
#[test]
fn v313_docs_mcp_md_documents_master_address() {
    let md = include_str!("../../../docs/MCP.md");
    let at = md.find("### chain.* \u{2014} FX chains").expect("chain section");
    let end = md[at..].find("### assets.*").map(|e| at + e).expect("section end");
    let sec = &md[at..end];
    assert!(sec.contains("track:\"master\""), "section documents the master address");
    assert!(sec.contains("script effects only"), "and its script-only law");
    let tool = crate::mcp::tools::table();
    let pick = tool.iter().find(|t| t.name == "chain.pick").unwrap();
    assert!(pick.description.contains("master"), "the tool description names it too");
}

// ── v403 (card t_e8cd1e20): the per-track whole-chain FX toggle ──────────
//
// Pins drive the REAL dispatcher and read back through the same tools the
// agent uses (observed-then-ack). The flag is the v402 engine atomic
// (Engine::set_chain_enabled, off-RT like solo), observable headless.

/// Row shape + default (on), set/get/list round-trip, per-track isolation,
/// and the PROJECT save carrying the flag (like the GUI toggle will).
#[test]
fn v403_mcp_chain_on_roundtrip() {
    let mut app = headless_app("v403chain");
    let l = structured(&mut app, "mixer.list", json!({}));
    assert_eq!(l["tracks"][0]["chain_on"], json!(true), "fresh: chain on");
    let g = structured(&mut app, "mixer.get", json!({"track": 1}));
    assert_eq!(g["chain_on"], json!(true), "get carries chain_on: {g}");

    let s = structured(&mut app, "mixer.set", json!({"track": 1, "control": "chain_on", "value": false}));
    assert_eq!(s["row"]["chain_on"], json!(false), "ack carries the OBSERVED row");
    assert!(!app.backend.engine.chain_enabled(1), "the v402 atomic really flipped");
    assert!(app.backend.engine.chain_enabled(0), "other tracks untouched");
    let g = structured(&mut app, "mixer.get", json!({"track": 1}));
    assert_eq!(g["chain_on"], json!(false));
    let l = structured(&mut app, "mixer.list", json!({}));
    assert_eq!(l["tracks"][0]["chain_on"], json!(true));
    assert_eq!(l["tracks"][1]["chain_on"], json!(false));

    let proj = app.build_project("v403".into());
    assert!(!proj.tracks[1].chain_on && proj.tracks[0].chain_on, "project save carries the flag");

    let s = structured(&mut app, "mixer.set", json!({"track": 1, "control": "chain_on", "value": true}));
    assert_eq!(s["row"]["chain_on"], json!(true));
    assert!(app.backend.engine.chain_enabled(1));
}

/// Guards: a non-boolean value and a missing/out-of-range track are refused
/// without touching the flag.
#[test]
fn v403_mcp_chain_on_guards() {
    let mut app = headless_app("v403guard");
    for bad in [json!(0), json!(1), json!("off"), json!(null)] {
        let e = is_error(&mut app, "mixer.set", json!({"track": 0, "control": "chain_on", "value": bad}));
        assert_eq!(e["error"], "invalid_params", "non-bool {bad} must be refused: {e}");
    }
    assert!(app.backend.engine.chain_enabled(0), "refusals never touch the flag");
    let e = is_error(&mut app, "mixer.set", json!({"control": "chain_on", "value": false}));
    assert_eq!(e["error"], "invalid_params", "needs a track: {e}");
    let e = is_error(&mut app, "mixer.set", json!({"track": 999, "control": "chain_on", "value": false}));
    assert_eq!(e["error"], "out_of_range", "{e}");
}

/// v710 (card t_473f1089): `chain.list` reports each slot's plugin latency.
/// A loaded fixture-latency plugin reports its 100 samples; a script slot
/// and a still-loading plugin row report 0 (negative controls).
#[test]
fn v710_chain_list_reports_slot_latency() {
    let mut app = headless_app("v710lat");
    let fx = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/v710")
        .join(if cfg!(windows) { "v710-lat-vst2.dll" } else { "v710-lat-vst2.so" });
    assert!(fx.is_file(), "v710 fixture missing: {}", fx.display());
    let entry = crate::vsthost::open(&fx, crate::vsthost::VstKind::V2, 48_000, None)
        .expect("fixture opens")
        .entry;
    app.fx_rows[0].push(crate::ui::ChainRow::Vst {
        state: None,
        path: fx.to_string_lossy().into_owned(),
        kind: crate::vsthost::VstKind::V2,
        plugin_id: None,
        name: "Lat".into(),
        params: Vec::new(),
        entry: Some(entry),
        open_rx: None,
        program: None,
        bypass: false,
        sc_srcs: 0,
    });
    let (_tx, rx) = std::sync::mpsc::channel();
    app.fx_rows[0].push(crate::ui::ChainRow::Vst {
        state: None,
        path: "/fake/held.vst3".into(),
        kind: crate::vsthost::VstKind::V3,
        plugin_id: None,
        name: "Held".into(),
        params: Vec::new(),
        entry: None,
        open_rx: Some(rx),
        program: None,
        bypass: false,
        sc_srcs: 0,
    });
    let pick = structured(&mut app, "chain.pick", json!({"track":0,"plugin":"chorus"}));
    assert_eq!(pick["status"], "added");
    let l = structured(&mut app, "chain.list", json!({"track":0}));
    let rows = l["rows"].as_array().expect("rows array");
    assert_eq!(rows.len(), 3, "{l}");
    let by_name = |n: &str| rows.iter().find(|r| r["name"] == n).unwrap_or_else(|| panic!("{n} in {l}"));
    assert_eq!(by_name("Lat")["latency_samples"], json!(100), "loaded plugin reports its latency");
    assert_eq!(by_name("Held")["latency_samples"], json!(0), "loading row reports 0");
    let script = rows.iter().find(|r| r["kind"] == "script").expect("script row");
    assert_eq!(script["latency_samples"], json!(0), "script slot reports 0");
}
