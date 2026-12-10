//! v293/MCP-09 pins — `automation.*` (card t_48c356ad, slice 4b).
//!
//! Pins drive the REAL dispatcher and read back through `automation.get` /
//! `automation.list` AND the `.slauto` file on disk (observed-then-ack).
//! Requirement -> pin map: ~/.hermes/cache/scratch/slooper-v293/REQUIREMENTS.md.

use serde_json::{Value, json};

use crate::automation::Automation;
use crate::mcp::testkit::{call, is_error, structured};
use crate::ui::{App, headless_app};

fn sr(app: &mut App) {
    app.sample_rate = 48_000;
}

fn nodes_json() -> Value {
    json!([{"t": 0, "v": 0.2}, {"t": 24_000, "v": 1.5, "c": 0.5}, {"t": 48_000, "v": 1.0}])
}

fn write_new(app: &mut App, name: &str, extra: Value) -> Value {
    let mut a = json!({"name": name, "target": "track.vol", "track": 1, "nodes": nodes_json()});
    for (k, v) in extra.as_object().unwrap() {
        a[k] = v.clone();
    }
    structured(app, "automation.write", a)
}

fn file_curve(row: &Value) -> Automation {
    let p = row["file"]["path"].as_str().unwrap();
    Automation::from_json(&std::fs::read_to_string(p).unwrap()).unwrap()
}

fn clip_total(app: &App) -> usize {
    app.arr
        .tracks
        .iter()
        .map(|t| t.lanes.iter().map(|l| l.clips.len()).sum::<usize>())
        .sum()
}

// ── A1 registration ───────────────────────────────────────────────────────

#[test]
fn v293_automation_table_registered() {
    let rows: Vec<(&str, bool, bool)> = crate::mcp::tools::table()
        .iter()
        .map(|t| (t.name, t.read, t.destructive))
        .collect();
    for (name, read, destr) in [
        ("automation.list", true, false),
        ("automation.get", true, false),
        ("automation.write", false, false),
        ("automation.record", false, false),
    ] {
        let hit = rows.iter().find(|(n, ..)| *n == name);
        assert!(hit.is_some(), "{name} must be registered (v293)");
        let (_, r, d) = hit.unwrap();
        assert_eq!((*r, *d), (read, destr), "{name}: readOnly/destructive flags");
    }
}

// ── A2 write NEW round trip ───────────────────────────────────────────────

#[test]
fn v293_automation_write_new_roundtrip() {
    let mut app = headless_app("v293awnew");
    sr(&mut app);
    let n0 = app.assets.len();
    let w = write_new(&mut app, "swell", json!({"position": 9_600}));
    assert_eq!(w["overwrote"], json!(false));
    let row = &w["asset"];
    assert_eq!(app.assets.len(), n0 + 1, "exactly one asset added");
    assert_eq!(row["target"], json!("track.vol"));
    assert_eq!(row["len_samples"], json!(48_000), "default length = the last node");
    assert_eq!(row["range"], json!({"min": 0.0, "max": 2.0}), "the target's native range is reported");
    // The clip really landed on track 1 at the agent's position.
    let clips = row["clips"].as_array().unwrap();
    assert_eq!(clips.len(), 1, "{row}");
    assert_eq!((clips[0]["track"].clone(), clips[0]["position"].clone()), (json!(1), json!(9_600)));
    assert!(app.arr.tracks[1].lanes[0].clips.iter().any(|c| c.pos == 9_600), "arrangement agrees");
    // The file on disk has the same curve (read back through the loader).
    let f = file_curve(row);
    assert_eq!(f.nodes.len(), 3);
    assert!((f.nodes[1].v - 1.5).abs() < 1e-6 && (f.nodes[1].c - 0.5).abs() < 1e-6, "{f:?}");
    // get + list read the same thing.
    let id = row["asset"].as_u64().unwrap();
    let g = structured(&mut app, "automation.get", json!({"asset": id}));
    assert_eq!(g["nodes"].as_array().unwrap().len(), 3);
    assert_eq!(g["nodes"][1], json!({"t": 24_000, "v": 1.5, "c": 0.5}));
    let l = structured(&mut app, "automation.list", json!({}));
    let hit = l["automation"].as_array().unwrap().iter().find(|r| r["asset"] == json!(id));
    assert!(hit.is_some_and(|r| r["nodes"] == json!(3) && r["target_label"] == json!("track volume")), "{l}");
    // The bar form places at the start of that 1-based bar.
    let w2 = write_new(&mut app, "bar3", json!({"bar": 3, "len_bars": 1.0}));
    let bar = app.bar_samples();
    assert_eq!(w2["asset"]["clips"][0]["position"], json!(2 * bar), "bar 3 = 2 bars in");
    assert_eq!(w2["asset"]["len_samples"], json!(bar), "len_bars fed the length");
}

// ── A3 write OVER in place ────────────────────────────────────────────────

#[test]
fn v293_automation_write_over_in_place() {
    let mut app = headless_app("v293awover");
    sr(&mut app);
    let first = write_new(&mut app, "lane", json!({"position": 0}));
    let id = first["asset"]["asset"].as_u64().unwrap();
    let n = app.assets.len();
    let clips_before = first["asset"]["clips"].clone();
    let over = structured(
        &mut app,
        "automation.write",
        json!({"asset": id, "nodes": [{"t": 0, "v": 1.0}, {"t": 48_000, "v": 0.0}]}),
    );
    assert_eq!(over["overwrote"], json!(true));
    assert_eq!(app.assets.len(), n, "overwrite adds nothing");
    let row = &over["asset"];
    assert_eq!(row["asset"], json!(id), "same asset id");
    assert_eq!(row["target"], json!("track.vol"), "target defaults to the asset's own");
    assert_eq!(row["nodes"].as_array().unwrap().len(), 2);
    assert_eq!(row["clips"], clips_before, "the placement is untouched");
    let f = file_curve(row);
    assert_eq!(f.nodes.len(), 2, "the .slauto file carries the new curve");
    assert!((f.nodes[1].v - 0.0).abs() < 1e-6);
    assert!(app.status.starts_with("MCP: automation"), "{}", app.status);
}

// ── A4 validation atomic ──────────────────────────────────────────────────

#[test]
fn v293_automation_write_refusals_atomic() {
    let mut app = headless_app("v293awbad");
    sr(&mut app);
    let n0 = app.assets.len();
    let clips0 = clip_total(&app);
    let ok = |extra: Value| {
        let mut a = json!({"name": "x", "target": "track.vol", "track": 0, "nodes": nodes_json()});
        for (k, v) in extra.as_object().unwrap() {
            a[k] = v.clone();
        }
        a
    };
    let without = |key: &str| {
        let mut a = ok(json!({}));
        a.as_object_mut().unwrap().remove(key);
        a
    };
    for (what, args, kind) in [
        ("unknown target", ok(json!({"target": "track.solo"})), "invalid_params"),
        ("garbage plugin target", ok(json!({"target": "fx:x:1"})), "invalid_params"),
        ("value above range", ok(json!({"nodes": [{"t": 0, "v": 0.0}, {"t": 10, "v": 2.5}]})), "out_of_range"),
        ("pan below range", ok(json!({"target": "track.pan", "nodes": [{"t": 0, "v": -1.5}, {"t": 10, "v": 0.0}]})), "out_of_range"),
        ("one node", ok(json!({"nodes": [{"t": 0, "v": 0.5}]})), "invalid_params"),
        ("duplicate t", ok(json!({"nodes": [{"t": 5, "v": 0.5}, {"t": 5, "v": 0.6}]})), "invalid_params"),
        ("descending t", ok(json!({"nodes": [{"t": 9, "v": 0.5}, {"t": 5, "v": 0.6}]})), "invalid_params"),
        ("negative t", ok(json!({"nodes": [{"t": -1, "v": 0.5}, {"t": 5, "v": 0.6}]})), "out_of_range"),
        ("t past length", ok(json!({"len_samples": 1000})), "out_of_range"),
        ("curvature out of range", ok(json!({"nodes": [{"t": 0, "v": 0.5, "c": 2.0}, {"t": 5, "v": 0.6}]})), "out_of_range"),
        ("two length forms", ok(json!({"len_samples": 90_000, "len_seconds": 2.0})), "invalid_params"),
        ("missing name", without("name"), "invalid_params"),
        ("track out of range", ok(json!({"track": 99})), "out_of_range"),
        ("two position forms", ok(json!({"position": 5, "bar": 2})), "invalid_params"),
        ("missing target on create", without("target"), "invalid_params"),
    ] {
        let e = is_error(&mut app, "automation.write", args);
        assert_eq!(e["error"], json!(kind), "{what}: {e}");
    }
    assert_eq!(app.assets.len(), n0, "refusals created no asset");
    assert_eq!(clip_total(&app), clips0, "…and placed no clip");
}

// ── A5 wrong kind / not found ─────────────────────────────────────────────

#[test]
fn v293_automation_wrong_kind_and_not_found() {
    let mut app = headless_app("v293akind");
    sr(&mut app);
    // Own fixture: an audio asset (the headless app's rack may hold none).
    let id = app.assets.len() as u32;
    app.assets.push(crate::assets::Asset::audio(
        id,
        "pcm".into(),
        std::path::PathBuf::from("pcm.wav"),
        vec![0.1f32; 100].into(),
        false,
    ));
    let nodes = json!([{"t": 0, "v": 0.5}, {"t": 10, "v": 0.6}]);
    let e = is_error(&mut app, "automation.get", json!({"asset": id}));
    assert_eq!(e["error"], json!("wrong_kind"), "{e}");
    let e = is_error(&mut app, "automation.write", json!({"asset": id, "nodes": nodes}));
    assert_eq!(e["error"], json!("wrong_kind"), "overwrite must never turn audio into a curve: {e}");
    assert!(app.assets[id as usize].automation.is_none(), "the audio asset is untouched");
    let e = is_error(&mut app, "automation.get", json!({"asset": 9999}));
    assert_eq!(e["error"], json!("not_found"), "{e}");
}

// ── A6 record: arm → move → stop bounces ──────────────────────────────────

#[test]
fn v293_automation_record_arm_move_stop_bounces() {
    let mut app = headless_app("v293arec");
    sr(&mut app);
    let n0 = app.assets.len();
    let a = structured(&mut app, "automation.record", json!({"track": 0, "armed": true}));
    assert_eq!((a["armed"].clone(), a["changed"].clone()), (json!(true), json!(true)), "{a}");
    assert!(app.auto_rec[0].armed, "the recorder is armed (the strip's state)");
    let l = structured(&mut app, "automation.list", json!({}));
    assert_eq!(l["recording"][0]["track"], json!(0), "list shows the armed recorder: {l}");
    // Move the control through the mixer tool (note_auto captures it).
    structured(&mut app, "mixer.set", json!({"track": 0, "control": "vol", "value": 100}));
    structured(&mut app, "mixer.set", json!({"track": 0, "control": "vol", "value": 60}));
    let l = structured(&mut app, "automation.list", json!({}));
    assert_eq!(l["recording"][0]["captured_controls"], json!(["track.vol"]), "{l}");
    let s = structured(&mut app, "automation.record", json!({"track": 0, "armed": false}));
    assert_eq!((s["armed"].clone(), s["changed"].clone()), (json!(false), json!(true)), "{s}");
    assert_eq!(app.assets.len(), n0 + 1, "stop bounced exactly one asset");
    let new = s["new_assets"].as_array().unwrap();
    assert_eq!(new.len(), 1, "{s}");
    assert_eq!(new[0]["target"], json!("track.vol"));
    assert!(new[0]["nodes"].as_u64().unwrap() >= 2);
    assert_eq!(new[0]["clips"][0]["track"], json!(0), "the clip is on the recorded track");
    assert!(!app.auto_rec[0].armed);
    // get agrees with the ack.
    let id = new[0]["asset"].as_u64().unwrap();
    let g = structured(&mut app, "automation.get", json!({"asset": id}));
    assert_eq!(g["target"], json!("track.vol"));
}

// ── A7 record set semantics ───────────────────────────────────────────────

#[test]
fn v293_automation_record_set_semantics() {
    let mut app = headless_app("v293aset");
    sr(&mut app);
    let n0 = app.assets.len();
    // Stopping an idle recorder: no-op that says so.
    let s = structured(&mut app, "automation.record", json!({"track": 2, "armed": false}));
    assert_eq!((s["changed"].clone(), s["armed"].clone()), (json!(false), json!(false)), "{s}");
    assert!(app.status.contains("already idle"), "{}", app.status);
    assert!(!app.auto_rec[2].armed, "nothing armed");
    // Arming twice must not stop what the first call started.
    structured(&mut app, "automation.record", json!({"track": 2, "armed": true}));
    let again = structured(&mut app, "automation.record", json!({"track": 2, "armed": true}));
    assert_eq!((again["changed"].clone(), again["armed"].clone()), (json!(false), json!(true)), "{again}");
    assert!(app.auto_rec[2].armed, "still armed");
    assert_eq!(app.assets.len(), n0, "no bounce happened");
    // Arming another track moves the single recorder (GUI law: one armed take).
    structured(&mut app, "automation.record", json!({"track": 4, "armed": true}));
    assert!(app.auto_rec[4].armed && !app.auto_rec[2].armed, "arming track 4 disarms track 2");
    // Bad inputs.
    assert_eq!(is_error(&mut app, "automation.record", json!({"track": 99, "armed": true}))["error"], json!("out_of_range"));
    assert_eq!(is_error(&mut app, "automation.record", json!({"track": 0}))["error"], json!("invalid_params"));
}

// ── A8 latch ──────────────────────────────────────────────────────────────

#[test]
fn v293_automation_read_only_latch() {
    let mut app = headless_app("v293alatch");
    sr(&mut app);
    app.mcp_read_only = true;
    let n0 = app.assets.len();
    for (name, args) in [
        ("automation.write", json!({"name": "n", "target": "track.vol", "track": 0, "nodes": nodes_json()})),
        ("automation.record", json!({"track": 0, "armed": true})),
    ] {
        let r = call(&mut app, name, args);
        assert_eq!(r["error"]["code"], -32003, "{name} refused while latched: {r}");
    }
    assert_eq!(app.assets.len(), n0);
    assert!(!app.auto_rec[0].armed, "nothing armed");
    structured(&mut app, "automation.list", json!({}));
    app.mcp_read_only = false;
    write_new(&mut app, "after", json!({}));
    assert_eq!(app.assets.len(), n0 + 1, "hot unlatch");
}

// ── A9 seam discipline ────────────────────────────────────────────────────

fn active_lines(src: &str) -> Vec<&str> {
    src.lines().filter(|l| !l.trim_start().starts_with("//")).collect()
}

#[test]
fn v293_automation_module_rides_manager_seams() {
    let src = include_str!("../mcp_automation.rs");
    let prod = src.split("#[cfg(test)]").next().unwrap();
    let active = active_lines(prod).join("\n");
    for bad in [
        concat!("assets", ".push("),
        concat!("place", "_auto("),
        concat!("arr", ".insert("),
        concat!("fs::", "write("),
        concat!("auto_rec", "[t].armed = "),
        concat!("automation = ", "Some("),
    ] {
        assert!(!active.contains(bad), "mcp_automation must use the manager's bodies, found `{bad}`");
    }
    for need in [
        concat!("app.create_auto", "_asset_at("),
        concat!("app.write_auto_asset", "_over("),
        concat!("app.toggle_auto", "_rec(t)"),
    ] {
        assert!(active.contains(need), "mcp_automation must call the seam `{need}`");
    }
    // …and the GUI's two save paths call the SAME bodies (no private copies).
    let ui = include_str!("../../ui.rs");
    let ui_prod = ui.split("\nmod tests").next().unwrap();
    let ui_active = active_lines(ui_prod).join("\n");
    assert!(ui_active.contains(concat!("self.write_auto_asset", "_over(k, &auto, &json)")), "auto_commit overwrite arm");
    assert!(ui_active.contains(concat!("self.create_auto_asset", "_at(auto, json, name, track, None)")), "manager save-new arm");
    assert_eq!(
        ui_active.matches(concat!("std::fs::write(&path, ", "json)")).count(),
        1,
        "the new-asset file write lives in create_auto_asset_at ONLY"
    );
}
