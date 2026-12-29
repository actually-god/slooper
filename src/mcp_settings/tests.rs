//! v108/MCP-02 pins — `settings.list/get/set` (card t_377dcec9).
//!
//! Pins drive the REAL dispatcher (`rpc::dispatch`), never the tool fns
//! (v107 contract), and read back through the same tools (the observed
//! surface the AC speaks of: "the pin observes the running value, not just
//! the file"). Requirement -> pin mapping lives in the card's
//! REQUIREMENTS.md (scratch/slooper-v108/).

use serde_json::{json, Value};

use crate::config::Config;
use crate::mcp::testkit::{self, call, cfg_text, is_error, structured};
use crate::mcp_settings;
use crate::ui::{headless_app, App, SHORTCUT_UNBOUND};

fn settings_list(app: &mut App) -> Vec<Value> {
    let s = structured(app, "settings.list", json!({}));
    assert!(s["count"].as_u64().unwrap() as usize >= 70, "config has ~79 persisted fields");
    s["settings"].as_array().unwrap().clone()
}

fn get_value(app: &mut App, name: &str) -> Value {
    structured(app, "settings.get", json!({"name": name}))["value"].clone()
}

// ── R1: parity — the surface IS the serde schema ──────────────────────────

#[test]
fn v108_settings_list_parity() {
    let mut app = headless_app("v108par");
    let entries = settings_list(&mut app);
    // THE auto-derivation proof: keys of to_value(Config::default()) —
    // the serde schema itself — equal the exposed names, both ways.
    let schema: Vec<String> = serde_json::to_value(Config::default())
        .unwrap()
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect();
    let exposed: Vec<String> = entries
        .iter()
        .map(|e| e["name"].as_str().unwrap().to_string())
        .collect();
    let mut s2 = exposed.clone();
    s2.sort();
    let missing: Vec<&String> = schema.iter().filter(|k| !exposed.contains(k)).collect();
    let extra: Vec<&String> = exposed.iter().filter(|k| !schema.contains(k)).collect();
    assert!(missing.is_empty(), "serde fields missing from settings.list: {missing:?}");
    assert!(extra.is_empty(), "settings.list exposes non-schema names: {extra:?}");
    assert_eq!(entries.len(), schema.len(), "exact count parity");
    assert!(s2.windows(2).all(|w| w[0] < w[1]), "names unique");
    // Every entry carries the schema fields the card demands.
    for e in &entries {
        assert!(e["json_type"].is_string(), "{e}");
        assert!(e["requires_restart"].is_boolean(), "{e}");
        assert!(e.get("value").is_some(), "{e}");
    }
    // Reverse completeness of the CLASSIFICATION tables (typo guard: a
    // LIVE/RESTART name that no longer exists in Config must go red).
    let all: Vec<&str> = entries
        .iter()
        .map(|e| e["name"].as_str().unwrap())
        .collect();
    for n in mcp_settings::LIVE.iter().chain(mcp_settings::RESTART) {
        assert!(all.contains(n), "classified name {n} is not a serialized Config field");
    }
}

// ── R2: reads report the RUNNING app, not the file ─────────────────────────

#[test]
fn v108_settings_get_and_list_live_values() {
    let mut app = headless_app("v108live");
    assert_eq!(get_value(&mut app, "snap_on"), json!(true), "default");
    // Live-write through the tool, then DELETE the file: a file-reading
    // surface would now fall back or fail — the live surface keeps the
    // running value untouched.
    let ack = structured(&mut app, "settings.set", json!({"name": "snap_on", "value": false}));
    assert_eq!(ack["applied"], "live");
    std::fs::remove_file(Config::path()).unwrap();
    assert_eq!(get_value(&mut app, "snap_on"), json!(false), "get reads RUNNING state");
    let found = settings_list(&mut app)
        .into_iter()
        .find(|e| e["name"] == "snap_on")
        .unwrap();
    assert_eq!(found["value"], json!(false), "list reads RUNNING state");
}

// ── R3: live tier applies through the real seams + echoes + persists ──────

#[test]
fn v108_settings_set_live_roundtrip() {
    let mut app = headless_app("v108set");
    // bool
    let ack = structured(&mut app, "settings.set", json!({"name": "snap_on", "value": false}));
    assert_eq!(ack["applied"], "live");
    assert_eq!(ack["requires_restart"], false);
    assert_eq!(ack["value"], json!(false), "observed-then-ack");
    assert_eq!(get_value(&mut app, "snap_on"), json!(false));
    assert!(cfg_text().contains("\"snap_on\": false"), "persists");
    assert!(app.status.contains("MCP: snap_on = false"), "status echo: {}", app.status);
    // int + string-field seam (metro_bpm lives in a String TextEdit)
    structured(&mut app, "settings.set", json!({"name": "roll_vel_step", "value": 9}));
    assert_eq!(get_value(&mut app, "roll_vel_step"), json!(9));
    structured(&mut app, "settings.set", json!({"name": "metro_bpm", "value": 97}));
    assert_eq!(get_value(&mut app, "metro_bpm"), json!(97));
    assert!(cfg_text().contains("\"metro_bpm\": 97"));
    // string enum -> theme mirror (visuals follow next frame)
    structured(&mut app, "settings.set", json!({"name": "theme", "value": "light"}));
    assert_eq!(get_value(&mut app, "theme"), json!("light"));
    // Array seam: the SHORT live list pads to the full padded table — the
    // readback is the LIVE state (132-entry table), not the submitted echo.
    structured(&mut app, "settings.set", json!({"name": "trk_vol", "value": [64, 32]}));
    let vol = get_value(&mut app, "trk_vol");
    let vol = vol.as_array().unwrap();
    assert_eq!((&vol[0], &vol[1]), (&json!(64), &json!(32)));
    assert!(vol[2..].iter().all(|v| *v == json!(crate::ui::VOL_UNITY_MIDI)), "rest padded");
    // clamped numeric + selection-invariant seam (n_tracks runs clamp_track_sel)
    structured(&mut app, "settings.set", json!({"name": "n_tracks", "value": 8}));
    assert_eq!(get_value(&mut app, "n_tracks"), json!(8));
    assert!(cfg_text().contains("\"n_tracks\": 8"));
}

#[test]
fn v108_settings_shortcuts_live_fill() {
    let mut app = headless_app("v108sc");
    // migrate_shortcuts only TRUSTS full-width tables (partial widths are
    // legacy remaps or defaults) — so the MCP contract is read-modify-write
    // of the full table. Read the current one, modify three slots:
    let cur = get_value(&mut app, "shortcuts");
    let mut table: Vec<Value> = cur.as_array().unwrap().clone();
    assert_eq!(table.len(), crate::ui::N_ACTIONS, "snapshot is full width");
    // The v35 go-to pair — the v108 product-bug fix: Home/End were bound in
    // the defaults but key_from_name dropped them on every load. They must
    // survive an MCP round trip now.
    let home_i = table.iter().position(|v| *v == json!("Home")).expect("default Home bind");
    let end_i = table.iter().position(|v| *v == json!("End")).expect("default End bind");
    table[0] = json!("Q"); // real rename
    table[1] = json!(SHORTCUT_UNBOUND); // explicit unbind (v206: only '!' stays unbound)
    table[3] = json!("ZogZogNotAKey"); // unparseable -> no recorded intent -> v206 re-fills the default
    structured(&mut app, "settings.set", json!({"name": "shortcuts", "value": table}));
    let got = get_value(&mut app, "shortcuts");
    let got = got.as_array().unwrap();
    assert_eq!(got[0], json!("Q"), "parsed shortcut applied live");
    assert_eq!(
        got[1],
        json!(SHORTCUT_UNBOUND),
        "explicit unbind honored — snapshot persists the v206 marker"
    );
    assert_eq!(
        got[3],
        json!("E"),
        "v206: an unparseable name is NO INTENT, so the default (E) heals in"
    );
    assert_eq!(got[home_i], json!("Home"), "Home survives the round trip (bug fix)");
    assert_eq!(got[end_i], json!("End"), "End survives the round trip (bug fix)");
    // And a persisted file carrying Home/End reaches a fresh Config load.
    assert!(cfg_text().contains("\"Home\"") && cfg_text().contains("\"End\""), "persisted");
    let cfg = Config::load();
    let names: Vec<Option<&str>> = cfg.shortcuts.iter().map(|s| s.as_deref()).collect();
    assert!(names.contains(&Some("Home")), "restart read keeps Home");
}

/// Combos go through `settings.set` / `settings.get` by the same names the
/// config file holds.
#[test]
fn v2030_settings_shortcuts_carry_combos() {
    let mut app = headless_app("v2030mcp");
    let mut table = get_value(&mut app, "shortcuts").as_array().unwrap().clone();
    let at = |a| crate::midi::MidiAction::idx(a);
    let (undo, redo) = (at(crate::midi::MidiAction::Undo), at(crate::midi::MidiAction::Redo));
    assert_eq!((&table[undo], &table[redo]), (&json!("Ctrl+Z"), &json!("Ctrl+Y")));
    table[0] = json!("Ctrl+J");
    table[1] = json!("J");
    table[2] = json!("Shift+Ctrl+J");
    table[undo] = json!("U"); // the bare name older clients write
    structured(&mut app, "settings.set", json!({"name": "shortcuts", "value": table}));
    let got = get_value(&mut app, "shortcuts");
    assert_eq!(got[0], json!("Ctrl+J"));
    assert_eq!(got[1], json!("J"));
    assert_eq!(got[2], json!("Ctrl+Shift+J"));
    assert_eq!(got[undo], json!("Ctrl+U"));
    assert_eq!(json!(Config::load().shortcuts), got, "the file holds the same names");

    // A second spelling of a taken combo is still a duplicate. Reject the
    // write before changing either the live bindings or the saved file.
    let mut duplicate = got.clone();
    duplicate[3] = json!("Cmd+J");
    let err = is_error(&mut app, "settings.set", json!({"name": "shortcuts", "value": duplicate}));
    assert!(err["message"].as_str().unwrap().contains("Ctrl+J"), "{err}");
    assert_eq!(get_value(&mut app, "shortcuts"), got);
    assert_eq!(json!(Config::load().shortcuts), got);
}

// ── R3 gold: the live apply path is OBSERVABLY real — the MCP server
// itself hot-starts from a settings.set ────────────────────────────────────

#[test]
fn v108_settings_mcp_enable_hotstarts() {
    let dir = std::env::temp_dir().join("slooper-mcp-v108hot");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::env::set_var(crate::paths::DATA_DIR_ENV, &dir);
    let mut app = headless_app("v108hot");
    let ctx = egui::Context::default();
    app.mcp_port = 0; // ephemeral, never a fixed port in tests (D6)
    assert!(!app.mcp.as_ref().unwrap().is_running());
    let ack = structured(&mut app, "settings.set", json!({"name": "mcp_enabled", "value": true}));
    assert_eq!(ack["applied"], "live");
    // The frame-loop sync is what starts the server — same as the Settings
    // checkbox path (v107), so the tool write reached the REAL seam.
    app.mcp_frame(&ctx);
    assert!(app.mcp.as_ref().unwrap().is_running(), "settings.set hot-started the server");
    // Port change hot-restarts (live, not restart-tier). RETARGETED v156:
    // the old probe wrote the SAME value (0 -> 0) and asserted the port
    // CHANGED — that only ever held because the port-0 rebind storm
    // re-bound every frame (t_13be8ef0). A config change is now required
    // to rebind, so the pin performs a REAL change to an exact value.
    let probe = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let fresh_port = probe.local_addr().unwrap().port();
    drop(probe);
    let old = app.mcp.as_ref().unwrap().port().unwrap();
    assert_ne!(fresh_port, old, "probe grabbed a genuinely different port (old is still bound)");
    structured(&mut app, "settings.set", json!({"name": "mcp_port", "value": fresh_port}));
    app.mcp_frame(&ctx);
    let now = app.mcp.as_ref().unwrap().port();
    assert_eq!(now, Some(fresh_port), "port change re-binds the listener, exactly");
    structured(&mut app, "settings.set", json!({"name": "mcp_enabled", "value": false}));
    app.mcp_frame(&ctx);
    assert!(!app.mcp.as_ref().unwrap().is_running(), "off applies live too");
    testkit::clear_data_dir();
    let _ = std::fs::remove_dir_all(&dir);
}

// ── R4: refusals — structured errors, NOTHING half-applied ────────────────

#[test]
fn v108_settings_set_rejects_types() {
    let mut app = headless_app("v108type");
    let before = cfg_text();
    for (name, value) in [
        ("snap_on", json!("yes")),         // string -> bool
        ("loop_mode", json!("area")),      // label is docs, not the value
        ("trk_vol", json!([300])),         // u8 range is serde's job
        ("metro_bpm", json!("fast")),      // not a number
        ("midi", json!({"action": 1})),    // object -> table
    ] {
        let e = is_error(&mut app, "settings.set", json!({"name": name, "value": value}));
        assert_eq!(e["error"], "invalid_params", "{name}={value}");
        let msg = call(&mut app, "settings.set", json!({"name": name, "value": value}))["result"]
            ["content"][0]["text"]
            .as_str()
            .unwrap()
            .to_string();
        assert!(msg.contains(name), "message names the field: {msg}");
    }
    assert_eq!(get_value(&mut app, "snap_on"), json!(true), "unchanged");
    assert_eq!(cfg_text(), before, "file untouched on refusal");
}

#[test]
fn v108_settings_set_rejects_domain() {
    let mut app = headless_app("v108dom");
    let before = cfg_text();
    for (name, value) in [
        ("loop_mode", json!(7)),      // > 2
        ("roll_vel_step", json!(0)),  // < 1
        ("roll_note_ticks", json!(0)), // < 1
        ("metro_bpm", json!(400)),    // > 300
        ("n_tracks", json!(129)),     // > MAX_LOOPS (128)
        ("theme", json!("neon")),     // not dark/light
        ("snap_sub", json!(5)),       // not in the SUBDIVISIONS table
        ("gui_scale", json!(9.0)),    // outside the product zoom clamp
    ] {
        let e = is_error(&mut app, "settings.set", json!({"name": name, "value": value}));
        assert_eq!(e["error"], "out_of_range", "{name}={value}");
    }
    assert_eq!(get_value(&mut app, "loop_mode"), json!(1), "loop_mode unchanged");
    assert_eq!(get_value(&mut app, "gui_scale"), json!(1.0), "zoom unchanged");
    assert_eq!(cfg_text(), before, "file untouched on refusal");
}

const V987_CUSTOM_PICKS: [&str; 3] = ["snap_custom", "q_custom", "auto_snap_custom"];

fn assert_custom_snap_refused(app: &mut App, name: &str, value: Value) {
    let before = cfg_text();
    let status = app.status.clone();
    let pending = |app: &App| {
        app.mcp_cfg_pending.borrow().iter()
            .map(|p| (p.name.clone(), p.prev.clone(), p.new.clone()))
            .collect::<Vec<_>>()
    };
    let old_pending = pending(app);
    let error = is_error(app, "settings.set", json!({"name": name, "value": value}));
    assert_eq!(error["error"], "out_of_range", "{name}={value}: {error}");
    assert!(error["message"].as_str().unwrap().contains(name), "{error}");
    assert_eq!(cfg_text(), before, "refusal must not rewrite config.json");
    assert_eq!(pending(app), old_pending, "refusal must not change the restart overlay");
    assert_eq!(app.status, status, "refusal must not echo a successful change");
}

#[test]
fn v987_custom_snap_pick_rejects_out_of_range() {
    let mut app = headless_app("v987-pick-range");
    let max = crate::quantize::MAX_DENOMINATOR;
    for name in V987_CUSTOM_PICKS {
        assert_custom_snap_refused(&mut app, name, json!(0));
        assert_custom_snap_refused(&mut app, name, json!(max + 1));
        let entry = structured(&mut app, "settings.get", json!({"name": name}));
        assert_eq!(entry["min"], 1);
        assert_eq!(entry["max"], max);
    }
}

#[test]
fn v987_custom_snap_presets_reject_lossy_values() {
    let mut app = headless_app("v987-list-domain");
    let name = "snap_custom_presets";
    for value in [
        json!([0]),
        json!([crate::quantize::MAX_DENOMINATOR + 1]),
        json!([5, 5]),
        json!((1..=crate::config::SNAP_CUSTOM_CAP as u32 + 1).collect::<Vec<_>>()),
    ] {
        assert_custom_snap_refused(&mut app, name, value);
    }
}

#[test]
fn v987_custom_snap_pick_checks_effective_presets() {
    drop(headless_app("v987-membership"));
    let mut cfg = Config::load();
    cfg.snap_custom_presets = vec![5, 7];
    cfg.snap_custom = Some(5);
    cfg.save().unwrap();
    let mut app = App::new(crate::audio::Backend::start());
    let list = "snap_custom_presets";
    // A replacement must not silently invalidate a live pick at next boot.
    assert_custom_snap_refused(&mut app, list, json!([7]));
    structured(&mut app, "settings.set", json!({"name": "snap_custom", "value": null}));
    structured(&mut app, "settings.set", json!({"name": "q_custom", "value": 7}));
    structured(&mut app, "settings.set", json!({"name": list, "value": [7, 11]}));
    for name in V987_CUSTOM_PICKS {
        assert_custom_snap_refused(&mut app, name, json!(5)); // live only
        structured(&mut app, "settings.set", json!({"name": name, "value": 11}));
    }
    assert_custom_snap_refused(&mut app, list, json!([7])); // pending picks
}

#[test]
fn v987_custom_snap_settings_survive_restart() {
    let mut app = headless_app("v987-restart");
    let list = "snap_custom_presets";
    let max = crate::quantize::MAX_DENOMINATOR;
    let mut presets: Vec<_> = (1..crate::config::SNAP_CUSTOM_CAP as u32).collect();
    presets.push(max);
    let unsorted: Vec<_> = presets.iter().rev().copied().collect();
    let ack = structured(&mut app, "settings.set", json!({"name": list, "value": unsorted}));
    assert_eq!(ack["applied"], "restart");
    assert_eq!(ack["pending"], json!(presets));
    assert_eq!(get_value(&mut app, list), json!([]), "restart-only list");
    for (name, value) in V987_CUSTOM_PICKS.into_iter().zip([json!(1), json!(max), Value::Null]) {
        let ack = structured(&mut app, "settings.set", json!({"name": name, "value": value}));
        assert_eq!(ack["pending"], value);
        assert_eq!(get_value(&mut app, name), Value::Null, "restart-only pick");
    }
    structured(&mut app, "settings.set", json!({"name": "snap_on", "value": false}));
    let cfg = Config::load();
    assert_eq!(cfg.snap_custom_presets, presets);
    assert_eq!((cfg.snap_custom, cfg.q_custom, cfg.auto_snap_custom), (Some(1), Some(max), None));
    drop(app);
    let mut restarted = App::new(crate::audio::Backend::start());
    assert_eq!(get_value(&mut restarted, list), json!(presets));
    for (name, value) in V987_CUSTOM_PICKS.into_iter().zip([json!(1), json!(max), Value::Null]) {
        assert_eq!(get_value(&mut restarted, name), value, "{name} survived boot");
    }
}

#[test]
fn v108_settings_unknown_field_lists_valid() {
    let mut app = headless_app("v108unk");
    for tool in ["settings.get", "settings.set"] {
        let args = json!({"name": "snapp_on", "value": false});
        let e = is_error(&mut app, tool, args.clone());
        assert_eq!(e["error"], "invalid_params");
        let msg = call(&mut app, tool, args)["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .to_string();
        assert!(msg.contains("unknown setting"), "{tool}: {msg}");
        assert!(msg.contains("snap_on"), "{tool}: refusal lists the valid names");
        assert!(msg.len() < 12_000, "bounded message");
    }
}

// ── R5 + R6: restart tier — surfaced, NOT half-applied, persists, clobber-
// resistant, and dropped when the user edits the field ────────────────────

#[test]
fn v108_settings_requires_restart() {
    let mut app = headless_app("v108rs");
    // Surfaced in the list schema:
    let e = settings_list(&mut app)
        .into_iter()
        .find(|e| e["name"] == "win_audio_backend")
        .unwrap();
    assert_eq!(e["requires_restart"], true);
    assert_eq!(e["value"], json!("auto"));
    assert_eq!(e["choices"], json!(["auto", "wasapi", "jack"]));
    // Set: persisted, LIVE state untouched (no half-apply):
    let ack = structured(
        &mut app,
        "settings.set",
        json!({"name": "win_audio_backend", "value": "wasapi"}),
    );
    assert_eq!(ack["applied"], "restart");
    assert_eq!(ack["requires_restart"], true);
    assert_eq!(ack["value"], json!("auto"), "running value unchanged");
    assert_eq!(ack["pending"], json!("wasapi"));
    assert!(app.status.contains("applies on next start"), "echo says so: {}", app.status);
    assert_eq!(get_value(&mut app, "win_audio_backend"), json!("auto"), "get too");
    assert!(cfg_text().contains("\"win_audio_backend\": \"wasapi\""), "persisted now");
}

#[test]
fn v108_settings_restart_persists_and_yields_to_user() {
    let mut app = headless_app("v108ovl");
    structured(
        &mut app,
        "settings.set",
        json!({"name": "win_audio_backend", "value": "wasapi"}),
    );
    // A later GUI-driven save (any live-tier set runs save_config) must
    // NOT resurrect the stale live value over the pending one:
    structured(&mut app, "settings.set", json!({"name": "snap_on", "value": false}));
    assert!(cfg_text().contains("\"win_audio_backend\": \"wasapi\""), "overlay survives saves");
    // Restart itself: the file is what App::new reads (Config::load IS the
    // startup read path), so the value arrives.
    assert_eq!(Config::load().win_audio_backend, "wasapi", "restart delivers it");
    // USER EDIT beats the overlay: change the live mirror the way the
    // backend picker does (test seam), then let any save run.
    app.test_edit_win_backend("jack");
    assert!(cfg_text().contains("\"win_audio_backend\": \"jack\""), "user owns the field");
    assert!(!cfg_text().contains("wasapi"), "stale pending fully dropped");
    structured(&mut app, "settings.set", json!({"name": "snap_on", "value": true}));
    assert!(cfg_text().contains("\"win_audio_backend\": \"jack\""), "entry stayed dropped");
}

// ── R7: metadata overlay + tier flags in the list schema ─────────────────

#[test]
fn v108_settings_list_schema_meta() {
    let mut app = headless_app("v108meta");
    let mut find = |n: &str| {
        settings_list(&mut app)
            .into_iter()
            .find(|e| e["name"] == n)
            .unwrap()
    };
    let m = find("theme");
    assert_eq!(m["choices"], json!(["dark", "light"]));
    let m = find("metro_bpm");
    assert_eq!(m["unit"], "BPM");
    assert_eq!(m["min"], 20);
    assert_eq!(m["max"], 300);
    let m = find("n_tracks");
    assert_eq!(
        (m["min"].as_i64(), m["max"].as_i64()),
        (Some(1), Some(crate::audio::MAX_LOOPS as i64)),
        "v850: n_tracks domain is the product MAX_LOOPS, not the stale 16"
    );
    let m = find("snap_sub");
    assert_eq!(m["choices"], json!([1, 2, 3, 4, 6, 8]), "derived from SUBDIVISIONS");
    let m = find("loop_mode");
    assert_eq!((m["min"].as_i64(), m["max"].as_i64()), (Some(0), Some(2)));
    // Tier flags: representative samples of both sides.
    for n in ["ports_in", "track_chain", "sampler_maps", "side_wins", "win_midi_inputs"] {
        assert_eq!(find(n)["requires_restart"], true, "{n} must be restart-tier");
    }
    for n in ["snap_on", "metro_bpm", "theme", "mcp_enabled", "trk_vol"] {
        assert_eq!(find(n)["requires_restart"], false, "{n} must be live-tier");
    }
}

// ── R9: read-only latch refuses the writer only ───────────────────────────

#[test]
fn v108_settings_read_only_latch() {
    let mut app = headless_app("v108latch");
    app.mcp_read_only = true;
    let r = call(&mut app, "settings.set", json!({"name": "snap_on", "value": false}));
    assert_eq!(r["error"]["code"], -32003, "latch refuses the writer");
    assert_eq!(get_value(&mut app, "snap_on"), json!(true), "nothing applied");
    // Reads live under the latch (goal: the agent may still observe).
    assert_eq!(get_value(&mut app, "snap_on"), json!(true));
    assert!(!settings_list(&mut app).is_empty());
}

// ── Classification COMPLETENESS: every live field actually has an apply
// arm (writing its current value back must succeed), and every restart
// field must answer "restart" — the total-match pin of the whole design. ──

#[test]
fn v108_settings_tier_coverage_all_fields() {
    let mut app = headless_app("v108cov");
    let entries = settings_list(&mut app);
    let mut live = 0usize;
    let mut restart = 0usize;
    for e in &entries {
        let name = e["name"].as_str().unwrap();
        let cur = e["value"].clone();
        let ack = structured(&mut app, "settings.set", json!({"name": name, "value": cur.clone()}));
        if e["requires_restart"] == true {
            restart += 1;
            assert_eq!(ack["applied"], "restart", "{name}");
        } else {
            live += 1;
            assert_eq!(ack["applied"], "live", "{name}");
            // rack_collapsed serializes from a HashSet — set-compare arrays
            // of strings so element order cannot flake.
            let same = match (&ack["value"], &cur) {
                (Value::Array(a), Value::Array(b))
                    if a.iter().all(|v| v.is_string()) && a.len() == b.len() =>
                {
                    let mut a: Vec<&Value> = a.iter().collect();
                    let mut b: Vec<&Value> = b.iter().collect();
                    a.sort_by_key(|v| v.to_string());
                    b.sort_by_key(|v| v.to_string());
                    a == b
                }
                (a, b) => a == b,
            };
            assert!(same, "{name}: live field echoes its value ({} vs {cur})", ack["value"]);
        }
    }
    assert!(live >= 55 && restart >= 20, "sanity: {live} live + {restart} restart");
}

/// The module docs promise this name: classification tables and the serde
/// schema agree in BOTH directions (typo in a table goes red even before
/// settings.list would surface it via entry()'s runtime refusal).
#[test]
fn v108_settings_classify_total() {
    let keys: Vec<String> = serde_json::to_value(Config::default())
        .unwrap()
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect();
    let classified: Vec<&str> =
        mcp_settings::LIVE.iter().chain(mcp_settings::RESTART).copied().collect();
    for k in &keys {
        assert!(classified.contains(&k.as_str()), "unclassified Config field {k}");
    }
    for c in &classified {
        assert!(keys.iter().any(|k| k == c), "classification names no field: {c}");
    }
    assert_eq!(classified.len(), keys.len(), "no duplicates in the tables");
    assert_eq!(mcp_settings::classify("snap_on"), Some(mcp_settings::Apply::Live));
    assert_eq!(mcp_settings::classify("ports_in"), Some(mcp_settings::Apply::Restart));
    assert_eq!(mcp_settings::classify("nope"), None);
}

// ── R8 slow tier: REAL client over a REAL socket, restart persistence ─────

#[test]
#[ignore = "slow-tier: real socket"]
fn v108_mcp_settings_socket_roundtrip_e2e() {
    // The card's first AC end to end: a real MCP-over-HTTP client against
    // a live lazily-started server (port 0 + endpoint file, MCP-01's
    // harness shape), driving the settings surface; then the restart read.
    let dir = testkit::isolated_data_dir("v108sock");
    let mut app = headless_app("v108sock");
    let ctx = egui::Context::default();
    let (port, token) = testkit::start_mcp_socket(&mut app, &ctx, None);

    let mut call = |body: &str| -> (u16, Option<String>) {
        testkit::socket_request(&mut app, port, &token, body)
    };
    let mut rpc_over = |id: i64, method: &str, params: Value| -> Value {
        let (st, body) = call(
            &json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}).to_string(),
        );
        assert_eq!(st, 200);
        serde_json::from_str(body.as_ref().unwrap()).unwrap()
    };

    // Real client sees the settings surface in tools/list.
    let v = rpc_over(1, "tools/list", json!({}));
    let names: Vec<&str> = v["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    for n in ["settings.list", "settings.get", "settings.set"] {
        assert!(names.contains(&n), "{n} advertised over the socket");
    }

    // settings.list over the socket.
    let v = rpc_over(
        2,
        "tools/call",
        json!({"name": "settings.list", "arguments": {}}),
    );
    let sc = &v["result"]["structuredContent"];
    assert!(sc["count"].as_u64().unwrap() >= 70, "full surface on the wire");

    // Live write over the socket.
    let v = rpc_over(
        3,
        "tools/call",
        json!({"name": "settings.set", "arguments": {"name": "metro_bpm", "value": 97}}),
    );
    assert_eq!(v["result"]["structuredContent"]["value"], 97);

    // Restart-tier write over the socket: surfaced + persisted.
    let v = rpc_over(
        4,
        "tools/call",
        json!({"name": "settings.set",
               "arguments": {"name": "win_audio_backend", "value": "wasapi"}}),
    );
    assert_eq!(v["result"]["structuredContent"]["requires_restart"], true);

    // A refusal answers as a structured domain error, not a transport one.
    let v = rpc_over(
        5,
        "tools/call",
        json!({"name": "settings.set", "arguments": {"name": "metro_bpm", "value": 4000}}),
    );
    assert_eq!(v["result"]["isError"], true);
    assert_eq!(v["result"]["structuredContent"]["error"], "out_of_range");

    // THE restart: Config::load() is exactly what the next app start reads.
    let cfg = Config::load();
    assert_eq!(cfg.metro_bpm, 97, "live-tier write persisted");
    assert_eq!(cfg.win_audio_backend, "wasapi", "restart-tier write persisted");

    testkit::clear_data_dir();
    let _ = std::fs::remove_dir_all(&dir);
}

/// v850: `settings.set n_tracks` accepts the whole product range 1..=MAX_LOOPS
/// (the GUI DragValue, App::new and project load all do); the live apply arm
/// must not clamp a value the meta admitted (old arm: `.clamp(1, 16)`).
#[test]
fn v850_settings_n_tracks_spans_max_loops() {
    let mut app = headless_app("v850nt");
    let max = crate::audio::MAX_LOOPS as i64;
    for n in [17i64, 40, max] {
        structured(&mut app, "settings.set", json!({"name": "n_tracks", "value": n}));
        assert_eq!(get_value(&mut app, "n_tracks"), json!(n), "live readback keeps {n}");
        assert!(cfg_text().contains(&format!("\"n_tracks\": {n}")), "persisted {n}");
    }
    let e = is_error(&mut app, "settings.set", json!({"name": "n_tracks", "value": max + 1}));
    assert_eq!(e["error"], "out_of_range");
    assert_eq!(get_value(&mut app, "n_tracks"), json!(max), "refusal leaves the live count");
}
