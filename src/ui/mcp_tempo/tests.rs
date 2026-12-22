//! v436 pins — `tempo.sections.*` (card t_a8287948).
//!
//! Pins drive the REAL dispatcher (`rpc::dispatch`, the v107 contract) and
//! read back through `tempo.sections.list` (observed-then-ack proof).

use serde_json::{Value, json};

use crate::mcp::testkit::{call, is_error, structured};
use crate::ui::{App, headless_app};

/// 48 kHz headless app with 120 bpm 4/4, history seeded.
fn rig(tag: &str) -> App {
    let mut app = headless_app(tag);
    app.sample_rate = 48_000;
    app.metro_bpm = "120".into();
    app.metro_num = "4".into();
    app.history_observe(false, true);
    app
}

fn list(app: &mut App) -> Value {
    structured(app, "tempo.sections.list", json!({}))
}

fn row(l: &Value, i: usize) -> (u64, u64, u64, u64, u64) {
    let r = &l["sections"][i];
    (
        r["bar"].as_u64().unwrap(),
        r["bpm"].as_u64().unwrap(),
        r["beats"].as_u64().unwrap(),
        r["den"].as_u64().unwrap(),
        r["sub"].as_u64().unwrap(),
    )
}

#[test]
fn v436_tempo_tools_registered_with_declared_flags() {
    let t = crate::mcp::tools::table();
    for (name, read, destr) in [
        ("tempo.sections.list", true, false),
        ("tempo.sections.add", false, false),
        ("tempo.sections.set", false, false),
        ("tempo.sections.remove", false, true),
    ] {
        let d = t.iter().find(|d| d.name == name).unwrap_or_else(|| panic!("{name} registered"));
        assert_eq!((d.read, d.destructive), (read, destr), "{name} flags");
    }
}

#[test]
fn v436_tempo_round_trip_add_list_set_remove() {
    let mut app = rig("v436rt");
    let l = list(&mut app);
    assert_eq!(l["count"], json!(1), "a fresh project is one section: {l}");
    assert_eq!(row(&l, 0), (1, 120, 4, 4, 1));

    // add: inherits section 0, overrides bpm; ack carries the new map.
    let a = structured(&mut app, "tempo.sections.add", json!({"bar": 5, "bpm": 90}));
    assert_eq!(a["added"], json!(1));
    assert_eq!(a["count"], json!(2));
    let l = list(&mut app);
    assert_eq!(row(&l, 1), (5, 90, 4, 4, 1), "inherits beats/den/sub: {l}");
    assert_eq!(app.tempo.len(), 2, "the GUI's own App.tempo store changed");
    assert!(app.backend.engine.tempo_map().is_some(), "published to the engine");

    // set: signature + move.
    let s = structured(
        &mut app,
        "tempo.sections.set",
        json!({"index": 1, "beats": 7, "den": 8, "bar": 9}),
    );
    assert_eq!(s["set"], json!(1));
    let l = list(&mut app);
    assert_eq!(row(&l, 1), (9, 90, 7, 8, 1), "{l}");
    assert_eq!(app.tempo.sections()[1].start_bar, 8, "model is 0-based");

    // set section 0 rides the top-bar boxes.
    structured(&mut app, "tempo.sections.set", json!({"index": 0, "bpm": 140, "sub": 2}));
    assert_eq!(app.metro_bpm, "140", "section 0 IS the bpm box");
    assert_eq!(row(&list(&mut app), 0), (1, 140, 4, 4, 2));

    // remove.
    let r = structured(&mut app, "tempo.sections.remove", json!({"index": 1}));
    assert_eq!((r["removed"].clone(), r["count"].clone()), (json!(1), json!(1)));
    assert_eq!(app.tempo.len(), 1);
    assert!(app.backend.engine.tempo_map().is_none(), "one section = legacy path");
}

#[test]
fn v436_tempo_invalid_signature_and_bpm_refused_with_standard_shape() {
    let mut app = rig("v436bad");
    structured(&mut app, "tempo.sections.add", json!({"bar": 3}));
    let before = list(&mut app);
    for (name, args, kind) in [
        ("tempo.sections.add", json!({"bar": 4, "bpm": 19}), "out_of_range"),
        ("tempo.sections.add", json!({"bar": 4, "bpm": 301}), "out_of_range"),
        ("tempo.sections.add", json!({"bar": 4, "beats": 0}), "out_of_range"),
        ("tempo.sections.add", json!({"bar": 4, "beats": 17}), "out_of_range"),
        ("tempo.sections.add", json!({"bar": 4, "den": 3}), "invalid_params"),
        ("tempo.sections.add", json!({"bar": 4, "den": 32}), "invalid_params"),
        ("tempo.sections.add", json!({"bar": 4, "sub": 17}), "out_of_range"),
        ("tempo.sections.add", json!({"bar": 4, "bpm": "fast"}), "invalid_params"),
        ("tempo.sections.add", json!({"bar": 1}), "invalid_params"),
        ("tempo.sections.add", json!({"bar": 0}), "out_of_range"),
        ("tempo.sections.add", json!({}), "invalid_params"),
        ("tempo.sections.add", json!({"bar": 3}), "invalid_params"),
        ("tempo.sections.set", json!({"index": 1, "bpm": 500}), "out_of_range"),
        ("tempo.sections.set", json!({"index": 1, "den": 5}), "invalid_params"),
        ("tempo.sections.set", json!({"index": 1}), "invalid_params"),
        ("tempo.sections.set", json!({"index": 9, "bpm": 100}), "not_found"),
        ("tempo.sections.set", json!({"index": 0, "bar": 4}), "invalid_params"),
        ("tempo.sections.set", json!({"index": 0, "sub": 5}), "invalid_params"),
        ("tempo.sections.set", json!({"index": 1, "bar": 1}), "invalid_params"),
        ("tempo.sections.remove", json!({"index": 0}), "invalid_params"),
        ("tempo.sections.remove", json!({"index": 5}), "not_found"),
    ] {
        let e = is_error(&mut app, name, args.clone());
        assert_eq!(e["error"], json!(kind), "{name} {args} -> {e}");
        assert!(e["message"].as_str().is_some_and(|m| !m.is_empty()), "{name} {args}: message");
    }
    assert_eq!(list(&mut app), before, "every refusal left the map untouched");
}

#[test]
fn v436_tempo_set_validates_before_applying_anything() {
    let mut app = rig("v436atomic");
    structured(&mut app, "tempo.sections.add", json!({"bar": 3}));
    let before = list(&mut app);
    // good bpm + bad den: nothing may land.
    is_error(&mut app, "tempo.sections.set", json!({"index": 1, "bpm": 100, "den": 3}));
    // good bpm + move onto a bar past no neighbour is fine; move to bar 1 is not.
    is_error(&mut app, "tempo.sections.set", json!({"index": 1, "bpm": 100, "bar": 1}));
    assert_eq!(list(&mut app), before);
}

#[test]
fn v436_tempo_edits_share_the_gui_history_one_undo_step_each() {
    let mut app = rig("v436undo");
    structured(&mut app, "tempo.sections.add", json!({"bar": 4, "bpm": 80}));
    app.history_observe(false, true);
    structured(&mut app, "tempo.sections.set", json!({"index": 1, "bpm": 60}));
    app.undo_project();
    assert_eq!(row(&list(&mut app), 1).1, 80, "undo reverts the set: {}", app.status);
    app.undo_project();
    assert_eq!(list(&mut app)["count"], json!(1), "undo removes the added section");
    app.redo_project();
    assert_eq!(list(&mut app)["count"], json!(2), "redo restores it");
}

#[test]
fn v436_tempo_add_move_keeps_sections_strictly_ordered() {
    let mut app = rig("v436order");
    structured(&mut app, "tempo.sections.add", json!({"bar": 3}));
    structured(&mut app, "tempo.sections.add", json!({"bar": 8}));
    let e = is_error(&mut app, "tempo.sections.set", json!({"index": 1, "bar": 8}));
    assert_eq!(e["error"], json!("invalid_params"), "{e}");
    let e = is_error(&mut app, "tempo.sections.set", json!({"index": 2, "bar": 3}));
    assert_eq!(e["error"], json!("invalid_params"), "{e}");
    structured(&mut app, "tempo.sections.set", json!({"index": 1, "bar": 7}));
    let l = list(&mut app);
    assert_eq!((row(&l, 1).0, row(&l, 2).0), (7, 8), "{l}");
}

#[test]
fn v436_tempo_read_only_latch_blocks_writes_keeps_list() {
    let mut app = rig("v436latch");
    app.mcp_read_only = true;
    for (name, args) in [
        ("tempo.sections.add", json!({"bar": 3})),
        ("tempo.sections.set", json!({"index": 0, "bpm": 100})),
        ("tempo.sections.remove", json!({"index": 1})),
    ] {
        let r = call(&mut app, name, args);
        assert_eq!(r["error"]["code"].as_i64(), Some(-32003), "{name} must hit the rpc gate");
    }
    assert_eq!(list(&mut app)["count"], json!(1));
    app.mcp_read_only = false;
}

#[test]
fn v436_tempo_add_refuses_a_full_map() {
    let mut app = rig("v436full");
    for b in 0..(crate::tempo::MAX_SECTIONS as u64 - 1) {
        structured(&mut app, "tempo.sections.add", json!({"bar": b + 2}));
    }
    assert_eq!(list(&mut app)["count"], json!(crate::tempo::MAX_SECTIONS));
    let e = is_error(&mut app, "tempo.sections.add", json!({"bar": 200}));
    assert_eq!(e["error"], json!("out_of_range"), "{e}");
}

/// v830 (debt sweep): the MCP argument helpers have ONE home each. A second
/// private copy of `opt_u64`/`ranged` (transport) or `want_track` (mixer) is
/// the duplicate the v830 sweep folded away; needles are concat!-split so
/// this file never matches itself, and the homes are asserted too so the
/// pin cannot pass vacuously on a renamed helper.
#[test]
fn v830_mcp_arg_helpers_have_one_home() {
    let tempo = include_str!("../mcp_tempo.rs");
    let instr = include_str!("../mcp_instrument.rs");
    let transport = include_str!("../mcp_transport.rs");
    let mixer = include_str!("../mcp_mixer.rs");
    let def = |s: &str, name: &str| {
        let needle = format!("{}{}(", "fn ", name);
        s.lines()
            .filter(|l| !l.trim_start().starts_with("//") && l.contains(&needle))
            .count()
    };
    assert_eq!(def(transport, "opt_u64"), 1, "home: mcp_transport");
    assert_eq!(def(transport, "ranged"), 1, "home: mcp_transport");
    assert_eq!(def(mixer, "want_track"), 1, "home: mcp_mixer");
    for (nm, s) in [("opt_int", tempo), ("opt_u64", tempo), ("ranged", tempo)] {
        assert_eq!(def(s, nm), 0, "mcp_tempo must reuse the transport helper, not redefine {nm}");
    }
    assert_eq!(def(instr, "want_track"), 0, "mcp_instrument reuses mcp_mixer::want_track");
    // Behavior unchanged: the shared helper still names the project's track range.
    let mut app = rig("v830track");
    let e = is_error(&mut app, "instrument.unbind", json!({"track": 99}));
    assert_eq!(e["error"], json!("out_of_range"), "{e}");
    assert!(e.to_string().contains("does not exist"), "{e}");
}
