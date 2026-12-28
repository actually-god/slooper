//! v290/MCP-07 pins — `transport.*` + `project.*` (card t_515ece15).
//!
//! Pins drive the REAL dispatcher (`rpc::dispatch`, the v107 contract) and
//! read back through the same tools the agent uses (observed-then-ack
//! proof). The headless engine runs NULL audio: the transport atomics are
//! real and directly observable, the RT thread never runs.
//! Requirement -> pin map: ~/.hermes/cache/scratch/slooper-v290/REQUIREMENTS.md.

use serde_json::json;

use crate::mcp::testkit::{call, is_error, structured};
use crate::ui::{App, headless_app};

/// A fresh project folder under the sandbox temp root (chained single-
/// component joins — the mixed-separator rule).
fn proj_dir(app: &mut App, tag: &str) -> std::path::PathBuf {
    let p = std::env::temp_dir().join(format!("sp-v290-{tag}")).join("projs");
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    app.project_dir = p.display().to_string();
    p
}

// ── registration + declared flags ─────────────────────────────────────────

#[test]
fn v290_mcp_table_registered() {
    let names: Vec<(&str, bool, bool, bool)> = crate::mcp::tools::table()
        .iter()
        .map(|t| (t.name, t.read, t.destructive, t.idempotent))
        .collect();
    for (name, read, destr) in [
        ("transport.get", true, false),
        ("transport.set", false, false),
        ("project.list", true, false),
        ("project.save", false, true),
        ("project.load", false, true),
    ] {
        let hit = names.iter().find(|(n, ..)| *n == name);
        assert!(hit.is_some(), "{name} must be registered (v290)");
        let (_, r, d, i) = hit.unwrap();
        assert_eq!(*r, read, "{name}: readOnlyHint flag");
        assert_eq!(*d, destr, "{name}: destructiveHint flag");
        assert!(*i, "{name}: idempotent (same args, same end state)");
    }
}

// ── transport ─────────────────────────────────────────────────────────────

#[test]
fn v290_mcp_transport_get_shape() {
    let mut app = headless_app("v290get");
    let s = structured(&mut app, "transport.get", json!({}));
    for k in [
        "playing", "recording", "armed_tracks", "position", "seconds", "bar", "beat",
        "project_len", "loop", "bpm", "beats", "metronome", "sample_rate",
    ] {
        assert!(s.get(k).is_some(), "transport.get must carry {k}: {s}");
    }
    assert_eq!(s["playing"], json!(false));
    assert_eq!(s["position"], json!(0));
    assert_eq!(s["bar"], json!(1), "bar.beat is 1-based");
    assert_eq!(s["beat"], json!(1));
    assert!(s["loop"]["on"].is_boolean() && s["loop"]["end"].is_u64());
    assert_eq!(s["sample_rate"], json!(48_000));
}

#[test]
fn v290_mcp_transport_play_stop_roundtrip() {
    let mut app = headless_app("v290play");
    let s = structured(&mut app, "transport.set", json!({"playing": true}));
    assert_eq!(s["transport"]["playing"], json!(true), "ack carries the OBSERVED row: {s}");
    assert!(app.backend.engine.transport_on(), "the engine atomic really flipped");
    assert!(s["status"].as_str().unwrap().contains("MCP"), "status echo: {s}");
    assert_eq!(
        structured(&mut app, "transport.get", json!({}))["playing"],
        json!(true),
        "a later read agrees"
    );
    // Idempotent: playing again changes nothing and still acks.
    let again = structured(&mut app, "transport.set", json!({"playing": true}));
    assert_eq!(again["transport"]["playing"], json!(true));
    // Stop holds the playhead where it was.
    app.backend.engine.force_pos(24_000);
    let st = structured(&mut app, "transport.set", json!({"playing": false}));
    assert_eq!(st["transport"]["playing"], json!(false));
    assert!(!app.backend.engine.transport_on());
    assert_eq!(st["transport"]["position"], json!(24_000), "STOP holds the position");
    assert!(app.status.contains("MCP: transport"), "the MCP echo gets the last word: {}", app.status);
}

#[test]
fn v290_mcp_transport_stop_commits_armed_midi_take_like_the_button() {
    // The Evt::Transport{on:false} mirror body is shared (transport_evt):
    // stopping over MCP must end an armed MIDI take exactly like the GUI.
    let mut app = headless_app("v290stopmidi");
    structured(&mut app, "transport.set", json!({"playing": true}));
    app.midi_rec[0].armed = true;
    structured(&mut app, "transport.set", json!({"playing": false}));
    assert!(
        !app.midi_rec[0].armed,
        "MCP stop must disarm/commit the MIDI take through the shared mirror body"
    );
}

#[test]
fn v290_mcp_transport_position_forms() {
    let mut app = headless_app("v290pos");
    let s = structured(&mut app, "transport.set", json!({"position": 96_000}));
    assert_eq!(s["transport"]["position"], json!(96_000));
    assert_eq!(app.backend.engine.pos(), 96_000);
    let s = structured(&mut app, "transport.set", json!({"seconds": 1.5}));
    assert_eq!(s["transport"]["position"], json!(72_000), "1.5 s @ 48 kHz");
    let bar = app.bar_samples();
    assert!(bar > 1, "a real bar length at a known rate");
    let s = structured(&mut app, "transport.set", json!({"bar": 3}));
    assert_eq!(s["transport"]["position"], json!(2 * bar), "bar 3 starts after two bars");
    assert_eq!(s["transport"]["bar"], json!(3));
    assert_eq!(s["transport"]["beat"], json!(1));
    // Seek + play in ONE call starts from the NEW position (apply order).
    // v561 retarget (card t_e74c0979): the `|| == 0` branch tolerated the OLD
    // PlayAll restart-at-top; v474 removed it — play starts exactly at the
    // seek target (NULL audio: the position cannot advance, so it is exact).
    let s = structured(&mut app, "transport.set", json!({"playing": true, "position": 48_000}));
    assert_eq!(s["transport"]["playing"], json!(true));
    assert_eq!(
        s["transport"]["position"],
        json!(48_000),
        "play starts at the NEW position, never restarts at 0 (v474/v561)"
    );
}

#[test]
fn v290_mcp_transport_tempo_loop_metronome() {
    let mut app = headless_app("v290grid");
    let s = structured(
        &mut app,
        "transport.set",
        json!({"bpm": 90, "beats": 3, "loop": true, "metronome": true}),
    );
    let t = &s["transport"];
    assert_eq!(t["bpm"], json!(90));
    assert_eq!(t["beats"], json!(3));
    assert_eq!(t["loop"]["on"], json!(true));
    assert_eq!(t["metronome"], json!(true));
    assert_eq!((app.metro_bpm.as_str(), app.metro_num.as_str()), ("90", "3"), "the boxes' own state");
    assert!(app.loop_tl && app.metro_on, "GUI mirrors carry the writes");
    // Each flag round-trips off again through its ONE home.
    let s = structured(&mut app, "transport.set", json!({"loop": false, "metronome": false}));
    assert_eq!(s["transport"]["loop"]["on"], json!(false));
    assert_eq!(s["transport"]["metronome"], json!(false));
    // The grid-tempo echo (commit_grid_tempo) names the committed values.
    structured(&mut app, "transport.set", json!({"bpm": 132}));
    assert!(app.status.contains("MCP: transport"));
}

#[test]
fn v290_mcp_transport_validation_is_atomic() {
    let mut app = headless_app("v290val");
    let loop_before = app.loop_tl;
    for (args, kind) in [
        (json!({}), "invalid_params"),
        (json!({"bpm": 19}), "out_of_range"),
        (json!({"bpm": 301}), "out_of_range"),
        (json!({"beats": 0}), "out_of_range"),
        (json!({"beats": 17}), "out_of_range"),
        (json!({"bar": 0}), "invalid_params"),
        (json!({"seconds": -1.0}), "invalid_params"),
        (json!({"position": -5}), "invalid_params"),
        (json!({"playing": "yes"}), "invalid_params"),
        (json!({"position": 1, "seconds": 1.0}), "invalid_params"),
    ] {
        let e = is_error(&mut app, "transport.set", args.clone());
        assert_eq!(e["error"], json!(kind), "{args}: {e}");
        assert!(!e["message"].as_str().unwrap_or_default().is_empty());
    }
    // A bad field NEVER half-applies the good ones beside it.
    let e = is_error(
        &mut app,
        "transport.set",
        json!({"playing": true, "loop": !loop_before, "bpm": 999}),
    );
    assert_eq!(e["error"], json!("out_of_range"));
    assert!(!app.backend.engine.transport_on(), "nothing started");
    assert_eq!(app.loop_tl, loop_before, "nothing toggled");
}

#[test]
fn v290_mcp_read_only_latch_covers_every_new_write() {
    let mut app = headless_app("v290latch");
    app.mcp_read_only = true;
    for (name, args) in [
        ("transport.set", json!({"playing": true})),
        ("project.save", json!({"name": "x"})),
        ("project.load", json!({"name": "x"})),
    ] {
        let r = call(&mut app, name, args);
        assert_eq!(
            r["error"]["code"].as_i64(),
            Some(-32003),
            "{name} under the latch must hit the rpc gate"
        );
    }
    assert!(!app.backend.engine.transport_on(), "the latch means NOTHING moves");
    // The reads survive.
    structured(&mut app, "transport.get", json!({}));
    structured(&mut app, "project.list", json!({}));
    app.mcp_read_only = false;
}

// ── project ───────────────────────────────────────────────────────────────

#[test]
fn v290_mcp_project_save_list_load_roundtrip() {
    let mut app = headless_app("v290proj");
    let dir = proj_dir(&mut app, "roundtrip");
    let l = structured(&mut app, "project.list", json!({}));
    assert_eq!(l["projects"], json!([]), "empty folder lists nothing");
    assert_eq!(l["current"], json!(null), "untitled");
    assert_eq!(l["dir"], json!(dir.to_string_lossy()));
    // An untitled project must be named.
    let e = is_error(&mut app, "project.save", json!({}));
    assert_eq!(e["error"], json!("invalid_params"));
    assert!(e["message"].as_str().unwrap().contains("name"), "{e}");

    structured(&mut app, "mixer.set", json!({"track": 0, "control": "vol", "value": 90}));
    let s = structured(&mut app, "project.save", json!({"name": "demo"}));
    assert_eq!(s["name"], json!("demo"));
    assert_eq!(s["current"], json!("demo"), "save-as makes it current");
    assert!(std::path::Path::new(s["path"].as_str().unwrap()).is_file(), "the file exists: {s}");
    assert!(s["status"].as_str().unwrap().starts_with("MCP: saved project"), "{s}");
    let l = structured(&mut app, "project.list", json!({}));
    assert_eq!(l["projects"][0]["name"], json!("demo"));
    assert_eq!(l["projects"][0]["current"], json!(true));

    // Plain re-save under the current name, then diverge and load back.
    structured(&mut app, "mixer.set", json!({"track": 0, "control": "vol", "value": 90}));
    structured(&mut app, "project.save", json!({}));
    structured(&mut app, "mixer.set", json!({"track": 0, "control": "vol", "value": 40}));
    assert_eq!(structured(&mut app, "mixer.get", json!({"track": 0}))["vol"], json!(40));
    let ld = structured(&mut app, "project.load", json!({"name": "demo"}));
    assert_eq!(ld["current"], json!("demo"));
    assert!(ld["transport"].is_object(), "load acks the observed transport");
    assert_eq!(
        structured(&mut app, "mixer.get", json!({"track": 0}))["vol"],
        json!(90),
        "the saved level came back through the real apply_load seam"
    );
    // path form
    structured(&mut app, "mixer.set", json!({"track": 0, "control": "vol", "value": 12}));
    let p = ld["path"].as_str().unwrap().to_string();
    structured(&mut app, "project.load", json!({"path": p}));
    assert_eq!(structured(&mut app, "mixer.get", json!({"track": 0}))["vol"], json!(90));
}

#[test]
fn v290_mcp_project_load_slices_and_tempo() {
    let mut app = headless_app("v290slices");
    proj_dir(&mut app, "slices");
    structured(&mut app, "transport.set", json!({"bpm": 90}));
    structured(&mut app, "project.save", json!({"name": "slow"}));
    structured(&mut app, "transport.set", json!({"bpm": 150}));
    // tempo slice OFF keeps the live tempo.
    structured(&mut app, "project.load", json!({"name": "slow", "slices": {"tempo": false}}));
    assert_eq!(structured(&mut app, "transport.get", json!({}))["bpm"], json!(150));
    structured(&mut app, "project.load", json!({"name": "slow"}));
    assert_eq!(structured(&mut app, "transport.get", json!({}))["bpm"], json!(90), "default = every slice");
}

#[test]
fn v290_mcp_project_save_overwrite_gate() {
    let mut app = headless_app("v290over");
    proj_dir(&mut app, "over");
    structured(&mut app, "project.save", json!({"name": "a"}));
    structured(&mut app, "project.save", json!({"name": "b"}));
    // Saving as another EXISTING name is the GUI's confirm gate -> refused.
    let e = is_error(&mut app, "project.save", json!({"name": "a"}));
    assert_eq!(e["error"], json!("invalid_params"));
    assert!(e["message"].as_str().unwrap().contains("overwrite"), "{e}");
    assert_eq!(app.proj_name, "b", "a refusal changes nothing");
    let ok = structured(&mut app, "project.save", json!({"name": "a", "overwrite": true}));
    assert_eq!(ok["current"], json!("a"));
    assert_eq!(ok["previous_current"], json!("b"));
    // Names are sanitized like the GUI prompt (no path escape).
    let s = structured(&mut app, "project.save", json!({"name": "../evil"}));
    assert!(!s["name"].as_str().unwrap().contains('/'), "{s}");
    assert!(
        std::path::Path::new(s["path"].as_str().unwrap()).starts_with(app.projects_dir()),
        "saves stay inside the project folder: {s}"
    );
}

#[test]
fn v290_mcp_project_load_errors_are_typed() {
    let mut app = headless_app("v290lerr");
    proj_dir(&mut app, "lerr");
    structured(&mut app, "project.save", json!({"name": "only"}));
    let e = is_error(&mut app, "project.load", json!({"name": "ghost"}));
    assert_eq!(e["error"], json!("not_found"));
    assert!(e["message"].as_str().unwrap().contains("only"), "lists what exists: {e}");
    assert_eq!(is_error(&mut app, "project.load", json!({}))["error"], json!("invalid_params"));
    assert_eq!(
        is_error(&mut app, "project.load", json!({"name": "only", "path": "x"}))["error"],
        json!("invalid_params")
    );
    let nofile = std::env::temp_dir().join("sp-v290-nope.slooper");
    assert_eq!(
        is_error(&mut app, "project.load", json!({"path": nofile.to_string_lossy()}))["error"],
        json!("not_found")
    );
    assert_eq!(
        is_error(&mut app, "project.load", json!({"name": "only", "slices": {"bogus": true}}))["error"],
        json!("invalid_params")
    );
    assert_eq!(app.proj_name, "only", "no failed load touched the project");
}

// ── seam-sharing source pins (needles concat!-split: no self-match) ───────

#[test]
fn v290_transport_event_arm_shares_the_mirror_body() {
    let ui = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src").join("ui.rs"),
    )
    .expect("src/ui.rs readable");
    let active = |needle: &str| {
        ui.lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .filter(|l| l.contains(needle))
            .count()
    };
    assert_eq!(
        active(concat!("Evt::Transport { on } => self.", "transport_evt(on)")),
        1,
        "the Evt::Transport arm must delegate to the ONE mirror body"
    );
    assert_eq!(
        active(concat!("app.", "commit_grid_tempo();")),
        1,
        "the topbar boxes must commit through the ONE grid-tempo home"
    );
    let me = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src")
            .join("ui")
            .join("mcp_transport.rs"),
    )
    .unwrap();
    for needle in [
        concat!("app.", "transport_evt("),
        concat!("app.", "commit_grid_tempo()"),
        concat!("app.", "set_loop_tl("),
        concat!("app.", "toggle_metro()"),
        concat!("app.", "do_save_now("),
        concat!("app.", "apply_load("),
    ] {
        assert!(me.contains(needle), "mcp_transport must ride the shared seam {needle}");
    }
}

/// v346: seconds/bar need the engine rate; at sr==0 they used to silently seek
/// to sample 0 / bar-1 (bar_samples clamps to 1) and ack it as observed.
/// Refused with `busy` BEFORE anything applies (atomic), as clips.pos_trio does.
#[test]
fn v346_transport_set_seconds_bar_refused_while_rate_unknown() {
    let mut app = headless_app("v346rate");
    app.sample_rate = 0;
    app.backend.engine.seek_to(777);
    for args in [
        json!({"seconds": 2.0}),
        json!({"bar": 4}),
        json!({"bar": 4, "bpm": 90}),
        json!({"seconds": 1.0, "metronome": true}),
    ] {
        let e = is_error(&mut app, "transport.set", args.clone());
        assert_eq!(e["error"], json!("busy"), "{args} must be refused at sr==0: {e}");
        assert!(e["message"].as_str().unwrap_or_default().contains("not ready"), "{args}: {e}");
        assert_eq!(app.backend.engine.pos(), 777, "{args}: playhead must not move");
    }
    assert!(!app.metro_on, "refusal is atomic: metronome flag must not half-apply");
    // raw position stays rate-independent
    let s = structured(&mut app, "transport.set", json!({"position": 1234}));
    assert_eq!(s["transport"]["position"], json!(1234));
}

/// v346 positive polarity: once the rate is known the same inputs seek correctly.
#[test]
fn v346_transport_set_seconds_bar_seek_when_rate_known() {
    let mut app = headless_app("v346ok");
    app.sample_rate = 48_000;
    let s = structured(&mut app, "transport.set", json!({"seconds": 2.0}));
    assert_eq!(s["transport"]["position"], json!(96_000));
    let bar = app.bar_samples();
    let s = structured(&mut app, "transport.set", json!({"bar": 4}));
    assert_eq!(s["transport"]["position"], json!(3 * bar));
    assert!(3 * bar > 3, "bar length must be a real length at a known rate");
}

// ── v561 (card t_e74c0979 / user-req-20261214-playhead-d-mcp-position) ────
// The MCP transport seam matches the uncapped-playhead engine (v456 seek +
// v474 roll): positions beyond the project end are accepted (SEEK_MAX only),
// play starts AT the playhead (no jump-to-0), project_len stays the CONTENT
// length. Requirement -> pin map:
// ~/.hermes/cache/scratch/slooper-v561/REQUIREMENTS.md

/// R1: `transport.set` position N beyond the project end is accepted and read
/// back EXACTLY (ack + engine atomic + a later get), and `project_len` stays
/// the content length — it is not stretched to the playhead and is no cap.
#[test]
fn v561_mcp_transport_position_beyond_project_end_roundtrips() {
    let mut app = headless_app("v561pos");
    let bar = app.bar_samples();
    let content_len = structured(&mut app, "transport.get", json!({}))["project_len"]
        .as_u64()
        .expect("project_len");
    // Far past the content end (an empty project's content_len is 0 or the
    // 1-bar floor), far below the sanity bound.
    let target = content_len + 50 * bar;
    let s = structured(&mut app, "transport.set", json!({"position": target}));
    assert_eq!(
        s["transport"]["position"],
        json!(target),
        "position N beyond the end is accepted verbatim: {s}"
    );
    assert_eq!(app.backend.engine.pos(), target, "the engine atomic really holds it");
    assert_eq!(
        structured(&mut app, "transport.get", json!({}))["position"],
        json!(target),
        "a later read agrees"
    );
    assert_eq!(
        s["transport"]["project_len"],
        json!(content_len),
        "project_len stays the CONTENT length — not a playhead cap"
    );
}

/// R1 (bound): the ONLY cap left is the SEEK_MAX sanity ceiling (v456 dropped
/// the project-end cap) — past it the playhead clamps AT the bound.
#[test]
fn v561_mcp_transport_position_clamps_at_seek_max_only() {
    let mut app = headless_app("v561max");
    let max = crate::audio::SEEK_MAX;
    let s = structured(&mut app, "transport.set", json!({"position": max + 999}));
    assert_eq!(s["transport"]["position"], json!(max), "SEEK_MAX is the ONLY bound: {s}");
    assert_eq!(app.backend.engine.pos(), max);
}

/// R2: playing from past the end PLAYS FROM THERE — no jump-to-0 (v474 removed
/// the PlayAll restart guard; the MCP seam mirrors it). NULL audio: the RT
/// thread never runs, so the position must hold EXACTLY through the play call.
#[test]
fn v561_mcp_transport_play_past_end_starts_there() {
    let mut app = headless_app("v561play");
    let bar = app.bar_samples();
    let past = 30 * bar; // past any content an empty project can hold
    structured(&mut app, "transport.set", json!({"position": past}));
    let s = structured(&mut app, "transport.set", json!({"playing": true}));
    assert_eq!(s["transport"]["playing"], json!(true));
    assert_eq!(
        s["transport"]["position"],
        json!(past),
        "play starts AT the playhead, never restarts at 0 (v474): {s}"
    );
    assert!(app.backend.engine.transport_on(), "the engine atomic really flipped");
    assert_eq!(app.backend.engine.pos(), past, "the position holds through the play call");
    // Seek + play in ONE call starts at the NEW target (apply order).
    structured(&mut app, "transport.set", json!({"playing": false}));
    let s2 = structured(&mut app, "transport.set", json!({"playing": true, "position": 7 * bar}));
    assert_eq!(s2["transport"]["playing"], json!(true));
    assert_eq!(s2["transport"]["position"], json!(7 * bar));
}

/// R3: the tool description strings state the new rule (read from the LIVE
/// registry, so a reverted description reds this), and docs/MCP.md — folded
/// from the registry — carries the same strings.
#[test]
fn v561_mcp_tool_descriptions_state_the_uncapped_rule() {
    let table = crate::mcp::tools::table();
    let set = table
        .iter()
        .find(|t| t.name == "transport.set")
        .expect("transport.set registered");
    assert!(
        !set.description.contains("restarts from the top"),
        "stale PlayAll restart rule in the description: {}",
        set.description
    );
    assert!(
        set.description.contains("rolls on past the project end until STOP"),
        "description must state the v474 roll rule: {}",
        set.description
    );
    let pos_desc = set.schema["properties"]["position"]["description"]
        .as_str()
        .expect("position description");
    assert!(
        !pos_desc.contains("clamped a little past the project end"),
        "stale project-end clamp in the position description: {pos_desc}"
    );
    assert!(
        pos_desc.contains("SEEK_MAX"),
        "position description must name the only bound: {pos_desc}"
    );
    let get = table
        .iter()
        .find(|t| t.name == "transport.get")
        .expect("transport.get registered");
    assert!(
        get.description.contains("CONTENT length"),
        "transport.get must document project_len as the content length: {}",
        get.description
    );
    // docs/MCP.md is folded from the registry — it carries the same strings.
    let doc = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("docs")
            .join("MCP.md"),
    )
    .expect("docs/MCP.md readable");
    assert!(
        doc.contains("rolls on past the project end until STOP"),
        "docs/MCP.md transport.set fold is stale"
    );
    assert!(doc.contains("CONTENT length"), "docs/MCP.md must document project_len");
    assert!(
        !doc.contains("clamped a little past the project end"),
        "docs/MCP.md still carries the stale position clamp"
    );
    assert!(
        !doc.contains("`playing:true` at/past the project end restarts from the top"),
        "docs/MCP.md still carries the stale PlayAll restart rule"
    );
}
