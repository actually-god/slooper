//! v293/MCP-09 pins — `bindings.*` (card t_48c356ad, slice 4c).
//!
//! Pins drive the REAL dispatcher; the persistence pin reads the config file
//! the headless sandbox writes (the `save_config` truth), and the GUI-twin
//! pin pushes the SAME message through the real `Evt::Midi` learn arm.
//! Requirement -> pin map: ~/.hermes/cache/scratch/slooper-v293/REQUIREMENTS.md.

use serde_json::{Value, json};

use crate::mcp::testkit::{call, cfg_text, is_error, structured};
use crate::midi::{MidiAction, MidiBind};
use crate::ui::headless_app;

fn slot_of(a: MidiAction) -> usize {
    MidiAction::idx(a)
}

fn row(list: &Value, slot: usize) -> &Value {
    list["bindings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["slot"] == json!(slot))
        .unwrap_or_else(|| panic!("slot {slot} in list"))
}

/// The binding the PERSISTED config file holds for `slot`'s action.
fn bound_in_config(slot: usize) -> Option<MidiBind> {
    let cfg: crate::config::Config = serde_json::from_str(&cfg_text()).expect("config parses");
    cfg.midi
        .iter()
        .find(|b| b.action == MidiAction::ALL[slot])
        .and_then(|b| b.bind)
}

// ── B1 registration ───────────────────────────────────────────────────────

#[test]
fn v293_bindings_table_registered() {
    let rows: Vec<(&str, bool, bool)> = crate::mcp::tools::table()
        .iter()
        .map(|t| (t.name, t.read, t.destructive))
        .collect();
    for (name, read, destr) in [
        ("bindings.list", true, false),
        ("bindings.set", false, false),
        ("bindings.remove", false, true),
    ] {
        let hit = rows.iter().find(|(n, ..)| *n == name);
        assert!(hit.is_some(), "{name} must be registered (v293)");
        let (_, r, d) = hit.unwrap();
        assert_eq!((*r, *d), (read, destr), "{name}: readOnly/destructive flags");
    }
}

// ── B2 list shape ─────────────────────────────────────────────────────────

#[test]
fn v293_bindings_list_shape() {
    let mut app = headless_app("v293blist");
    let l = structured(&mut app, "bindings.list", json!({}));
    assert_eq!(l["slots"], json!(MidiAction::ALL.len()));
    let rows = l["bindings"].as_array().unwrap();
    assert_eq!(rows.len(), MidiAction::ALL.len(), "one row per slot (no Reserved holes in the table)");
    let play = slot_of(MidiAction::PlayAll);
    let r = row(&l, play);
    for k in ["slot", "action", "continuous", "binding"] {
        assert!(r.get(k).is_some(), "row carries {k}: {r}");
    }
    assert_eq!(r["action"], json!("play all"));
    assert_eq!(r["continuous"], json!(false));
    assert_eq!(row(&l, slot_of(MidiAction::VolMaster))["continuous"], json!(true), "the one knob action");
    // bound_only filters to bound rows; the count agrees.
    app.midi_binds[play] = Some(MidiBind { ty: 1, ch: 2, d1: 64 });
    let b = structured(&mut app, "bindings.list", json!({"bound_only": true}));
    let want = app.midi_binds.iter().filter(|b| b.is_some()).count();
    assert_eq!(b["bound"], json!(want));
    assert_eq!(b["bindings"].as_array().unwrap().len(), want);
    let r = row(&b, play);
    assert_eq!(r["binding"]["type"], json!("CC"));
    assert_eq!(r["binding"]["channel"], json!(3), "channel is printed 1-based like the table (ch03)");
    assert_eq!(r["binding"]["number"], json!(64));
    assert!(r["binding"]["label"].as_str().unwrap().contains("ch03"), "{r}");
}

// ── B3 set round trip + persistence ───────────────────────────────────────

#[test]
fn v293_bindings_set_roundtrip_persists() {
    let mut app = headless_app("v293bset");
    let slot = slot_of(MidiAction::PlayAll);
    // A stale calibration the plain rebind must drop (GUI law).
    app.knob_cal[slot] = Some(crate::config::MidiAxisCal { slot: slot as u16, lo: 10, hi: 100 });
    let s = structured(&mut app, "bindings.set", json!({"slot": slot, "type": "cc", "channel": 3, "number": 64}));
    assert_eq!(s["row"]["binding"]["type"], json!("CC"), "type is case-insensitive: {s}");
    assert_eq!(s["row"]["binding"]["channel"], json!(3));
    assert_eq!(s["row"]["binding"]["number"], json!(64));
    assert_eq!(app.midi_binds[slot], Some(MidiBind { ty: 1, ch: 2, d1: 64 }), "channel 3 stores 0-based 2");
    assert!(app.knob_cal[slot].is_none(), "calibration dropped like a GUI rebind");
    assert!(s["status"].as_str().unwrap().starts_with("MCP: bound play all to"), "{s}");
    // Persisted: the config file the sandbox writes carries it.
    assert_eq!(bound_in_config(slot), Some(MidiBind { ty: 1, ch: 2, d1: 64 }), "save_config ran");
    // list agrees (observed through the reader).
    let l = structured(&mut app, "bindings.list", json!({}));
    assert_eq!(row(&l, slot)["binding"]["number"], json!(64));
    // Rebinding replaces.
    structured(&mut app, "bindings.set", json!({"slot": slot, "type": "NOTE", "channel": 1, "number": 36}));
    assert_eq!(app.midi_binds[slot], Some(MidiBind { ty: 0, ch: 0, d1: 36 }));
    assert_eq!(bound_in_config(slot), Some(MidiBind { ty: 0, ch: 0, d1: 36 }));
}

// ── B4 set == GUI learn commit ────────────────────────────────────────────

#[test]
fn v293_bindings_set_matches_gui_learn() {
    // GUI side: arm the cell, send the message through the REAL Evt::Midi arm.
    let slot = slot_of(MidiAction::StopAll);
    let mut gui = headless_app("v293bgui");
    gui.arm_midi_slot(slot);
    gui.handle_evt(crate::audio::Evt::Midi(crate::audio::RawMidiMsg { bytes: vec![0xB4, 21, 99] }));
    assert_eq!(gui.midi_binds[slot], Some(MidiBind { ty: 1, ch: 4, d1: 21 }), "fixture: the learn bound it");
    let gui_status = gui.status.clone();
    let gui_cfg = bound_in_config(slot);
    // MCP side (fresh sandbox): same message by number.
    let mut mcp = headless_app("v293bmcp");
    structured(&mut mcp, "bindings.set", json!({"slot": slot, "type": "CC", "channel": 5, "number": 21}));
    assert_eq!(mcp.midi_binds[slot], gui.midi_binds[slot], "identical stored binding");
    assert_eq!(bound_in_config(slot), gui_cfg, "identical persisted binding");
    assert_eq!(mcp.status, format!("MCP: {gui_status}"), "the GUI's own echo, prefixed MCP:");
}

// ── B5 also_fires ─────────────────────────────────────────────────────────

#[test]
fn v293_bindings_also_fires() {
    let mut app = headless_app("v293balso");
    let (a, b) = (slot_of(MidiAction::PlayAll), slot_of(MidiAction::StopAll));
    let first = structured(&mut app, "bindings.set", json!({"slot": a, "type": "NOTE", "channel": 1, "number": 60}));
    assert_eq!(first["also_fires"], json!([]), "{first}");
    let second = structured(&mut app, "bindings.set", json!({"slot": b, "type": "NOTE", "channel": 1, "number": 60}));
    let also = second["also_fires"].as_array().unwrap();
    assert_eq!(also.len(), 1, "sharing is allowed (GUI) but reported: {second}");
    assert_eq!(also[0]["slot"], json!(a));
    assert_eq!(app.midi_binds[a], app.midi_binds[b], "both stay bound — nothing was stolen");
}

// ── B6 remove ─────────────────────────────────────────────────────────────

#[test]
fn v293_bindings_remove_roundtrip_and_noop() {
    let mut app = headless_app("v293brem");
    let slot = slot_of(MidiAction::Metronome);
    structured(&mut app, "bindings.set", json!({"slot": slot, "type": "PC", "channel": 2, "number": 7}));
    assert!(bound_in_config(slot).is_some());
    let r = structured(&mut app, "bindings.remove", json!({"slot": slot}));
    assert_eq!(r["removed"], json!(true), "{r}");
    assert_eq!(r["row"]["binding"], Value::Null);
    assert!(app.midi_binds[slot].is_none());
    assert!(bound_in_config(slot).is_none(), "the clear persisted");
    assert!(r["status"].as_str().unwrap().starts_with("MCP: cleared MIDI binding"), "{r}");
    // Again: a no-op that says so, and changes nothing.
    let r2 = structured(&mut app, "bindings.remove", json!({"slot": slot}));
    assert_eq!(r2["removed"], json!(false), "{r2}");
    assert!(r2["status"].as_str().unwrap().contains("nothing to clear"), "{r2}");
}

// ── B7 refusals atomic ────────────────────────────────────────────────────

#[test]
fn v293_bindings_refusals_are_atomic() {
    let mut app = headless_app("v293bbad");
    let slot = slot_of(MidiAction::PlayAll);
    let before = app.midi_binds;
    let n = MidiAction::ALL.len();
    for (what, args, kind) in [
        ("slot out of range", json!({"slot": n, "type": "CC", "channel": 1, "number": 1}), "out_of_range"),
        ("slot missing", json!({"type": "CC", "channel": 1, "number": 1}), "invalid_params"),
        ("type unknown", json!({"slot": slot, "type": "SYSEX", "channel": 1, "number": 1}), "invalid_params"),
        ("type missing", json!({"slot": slot, "channel": 1, "number": 1}), "invalid_params"),
        ("channel 0", json!({"slot": slot, "type": "CC", "channel": 0, "number": 1}), "out_of_range"),
        ("channel 17", json!({"slot": slot, "type": "CC", "channel": 17, "number": 1}), "out_of_range"),
        ("number 128", json!({"slot": slot, "type": "CC", "channel": 1, "number": 128}), "out_of_range"),
        ("number missing", json!({"slot": slot, "type": "CC", "channel": 1}), "invalid_params"),
    ] {
        let e = is_error(&mut app, "bindings.set", args);
        assert_eq!(e["error"], json!(kind), "{what}: {e}");
    }
    assert_eq!(is_error(&mut app, "bindings.remove", json!({"slot": n}))["error"], json!("out_of_range"));
    assert_eq!(app.midi_binds, before, "no refusal touched the table");
    assert_eq!(is_error(&mut app, "bindings.list", json!({"bound_only": 3}))["error"], json!("invalid_params"));
}

// ── B8 latch ──────────────────────────────────────────────────────────────

#[test]
fn v293_bindings_read_only_latch() {
    let mut app = headless_app("v293blatch");
    let slot = slot_of(MidiAction::PlayAll);
    structured(&mut app, "bindings.set", json!({"slot": slot, "type": "CC", "channel": 1, "number": 5}));
    app.mcp_read_only = true;
    for (name, args) in [
        ("bindings.set", json!({"slot": slot, "type": "CC", "channel": 1, "number": 9})),
        ("bindings.remove", json!({"slot": slot})),
    ] {
        let r = call(&mut app, name, args);
        assert_eq!(r["error"]["code"], -32003, "{name} refused while latched: {r}");
    }
    assert_eq!(app.midi_binds[slot], Some(MidiBind { ty: 1, ch: 0, d1: 5 }), "nothing changed");
    structured(&mut app, "bindings.list", json!({}));
    app.mcp_read_only = false;
    structured(&mut app, "bindings.remove", json!({"slot": slot}));
    assert!(app.midi_binds[slot].is_none(), "hot unlatch");
}

// ── B9 seam discipline ────────────────────────────────────────────────────

fn active_lines(src: &str) -> Vec<&str> {
    src.lines().filter(|l| !l.trim_start().starts_with("//")).collect()
}

#[test]
fn v293_bindings_module_rides_gui_commit_bodies() {
    let src = include_str!("../mcp_bindings.rs");
    let prod = src.split("#[cfg(test)]").next().unwrap();
    let active = active_lines(prod).join("\n");
    // READS of the table are fine (row / also_fires); WRITES + persistence are not.
    for bad in [
        concat!("midi_binds", "[slot] = "),
        concat!("knob_cal", "[slot] = "),
        concat!("save_", "config("),
    ] {
        assert!(!active.contains(bad), "mcp_bindings must not write the table itself (`{bad}`)");
    }
    assert!(active.contains(concat!("app.commit_midi", "_bind(")), "set rides the learn commit");
    assert!(active.contains(concat!("app.clear_midi", "_bind(")), "remove rides the cell clear");
    // The GUI's learn arm and Delete arm call the SAME bodies.
    let ui = include_str!("../../ui.rs");
    let ui_prod = ui.split("\nmod tests").next().unwrap();
    let ui_active = active_lines(ui_prod).join("\n");
    assert!(ui_active.contains(concat!("self.commit_midi", "_bind(slot, bind)")), "learn arm");
    assert!(ui_active.contains(concat!("self.clear_midi", "_bind(slot)")), "Delete arm");
    assert_eq!(
        ui_active.matches(concat!("\"cleared MIDI binding", ": {}\"")).count(),
        1,
        "the clear echo lives in clear_midi_bind ONLY"
    );
}
