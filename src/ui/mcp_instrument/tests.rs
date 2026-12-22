//! v315 pins — `instrument.*` (card t_3b5e2c10): the ♪ picker as MCP.
//!
//! Every pin drives the REAL dispatcher (`rpc::dispatch` via the testkit)
//! and reads back through the tools the agent itself uses — observed-then-ack,
//! never mirror poking. Requirement -> pin mapping:
//! ~/.hermes/cache/scratch/slooper-v315/REQUIREMENTS.md.

use serde_json::json;

use crate::config::Config;
use crate::mcp::testkit::{call, cfg_text, is_error, structured};
use crate::ui::{App, headless_app};

/// A scanned fake instrument (the v17 pin's entry): the path never loads,
/// so the async bind lands as Err — the R4 row-status transition.
fn fake_vsti(name: &str, path: &str) -> crate::vsthost::VstEntry {
    crate::vsthost::VstEntry {
        path: std::path::PathBuf::from(path),
        kind: crate::vsthost::VstKind::V3,
        plugin_id: None,
        name: name.into(),
        vendor: "nosoft".into(),
        instrument: true,
        error: None,
    }
}

fn mark_scanned(app: &mut App, entries: Vec<crate::vsthost::VstEntry>) {
    app.vst_scanned = true;
    app.vst_scan = entries;
}

/// Quiesce the ONE shared plugin GUI lane before a pin starts its clock.
///
/// Root cause of the full-suite flake (t_46b72cd4): `instrument.list` /
/// `instrument.bind` call `ensure_plugin_scan`, which queues a `scan_async`
/// job over the REAL system plugin folders (`/usr/lib/vst3`, `/usr/lib/clap`
/// ... are absolute, so the HOME sandbox cannot hide them) on the single
/// `vst2-gui` thread. A sibling pin that ends with that scan still running
/// leaves the whole backlog (dlopen + instantiate of every installed plugin,
/// seconds on a loaded host) ahead of the NEXT pin's async bind, and the
/// bind's 5 s pump budget silently measured somebody else's scan. A no-op
/// job posted behind the backlog returns exactly when the lane is free, so
/// the pump budget below measures only this pin's own bind. Bounded: a lane
/// that never drains fails loudly instead of hanging the suite.
fn settle_gui_lane() {
    let t0 = std::time::Instant::now();
    let (tx, rx) = std::sync::mpsc::channel();
    crate::vsthost::post(move || {
        let _ = tx.send(());
    });
    rx.recv_timeout(std::time::Duration::from_secs(120))
        .expect("the vst2-gui lane never drained its backlog (a stuck leaked scan?)");
    eprintln!("[v315] vst2-gui lane settled after {} ms", t0.elapsed().as_millis());
}

/// Pump the async plugin loaders to a verdict (the test rig's own pump).
/// Settles the shared GUI lane FIRST: the bind job is already queued ahead
/// of the settle marker, so returning from the settle means the load ran.
fn pump_vst(app: &mut App) {
    pump_vst_polls(app, 200);
}

/// [`pump_vst`] with an explicit poll budget (25 ms each) AFTER the settle.
fn pump_vst_polls(app: &mut App, polls: usize) {
    settle_gui_lane();
    assert!(pump_vst_n(app, polls), "async synth bind never landed");
}

/// `n` x 25 ms polls of the async loaders; true once every slot drained.
fn pump_vst_n(app: &mut App, n: usize) -> bool {
    for _ in 0..n {
        app.poll_vst_opens();
        if app.vst_synth_open.iter().all(|s| s.is_none()) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    false
}

fn row(app: &mut App, t: usize) -> serde_json::Value {
    structured(app, "instrument.list", json!({"track": t}))["tracks"][0].clone()
}

// ── R1: registration + declared flags ─────────────────────────────────────

#[test]
fn v315_instrument_registered() {
    let names: Vec<(&str, bool, bool)> = crate::mcp::tools::table()
        .iter()
        .map(|t| (t.name, t.read, t.destructive))
        .collect();
    for (name, read, destr) in [
        ("instrument.list", true, false),
        ("instrument.bind", false, false),
        ("instrument.unbind", false, true),
    ] {
        let hit = names.iter().find(|(n, ..)| *n == name);
        assert!(hit.is_some(), "{name} must be registered (v315)");
        let (_, r, d) = hit.unwrap();
        assert_eq!(*r, read, "{name}: readOnlyHint flag");
        assert_eq!(*d, destr, "{name}: destructiveHint flag");
    }
}

/// The registry count moved 65 -> 68 (the v311 back-merge tripwire keeps
/// its shape: 50 slot + 14 main-only + backend.stats + 3 v315).
#[test]
fn v315_registry_count() {
    let n = crate::mcp::tools::table().len();
    assert_eq!(n, 73, "registry = 50 slot + 14 main-only + backend.stats + instrument.* + settings.reload_themes (v472)");
}

// ── R2/R3: the card's literal AC — fresh project, bind, describe ─────────

#[test]
fn v315_fresh_project_bind_then_describe() {
    let mut app = headless_app("v315e2e");
    // Fresh project: nothing bound, the catalog answers without a window.
    let l = structured(&mut app, "instrument.list", json!({}));
    assert!(l["scripts"].as_array().unwrap().iter().any(|s| s["id"] == "sampler"));
    for tr in l["tracks"].as_array().unwrap() {
        assert_eq!(tr["binding"], serde_json::Value::Null, "nothing bound yet: {tr}");
    }
    // Bind a script synth over the ♪ seam.
    let b = structured(&mut app, "instrument.bind", json!({"track": 1, "instrument": "sampler"}));
    assert_eq!(b["status"], "bound", "{b}");
    assert_eq!(b["instrument"]["binding"], json!("sampler"));
    assert_eq!(b["instrument"]["status"], "ready");
    assert_eq!(b["instrument"]["native"], json!(true));
    // The observed instance is reachable by the instance tools.
    let inst = structured(&mut app, "plugins.instances", json!({"track": 1}));
    assert!(
        inst["instances"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["track"] == 1 && i["stem"] == "sampler"),
        "the bound synth shows up where agents look: {inst}"
    );
    // …and by plugin.describe — end to end (the card's AC).
    let d = structured(&mut app, "plugin.describe", json!({"track": 1}));
    assert_eq!(d["stem"], "sampler");
    assert!(!d["params"].as_array().unwrap().is_empty(), "params: {d}");
    // Persistence: the GUI's own seam wrote the project config.
    let cfg: Config = serde_json::from_str(&cfg_text()).unwrap();
    assert_eq!(cfg.track_synth[1].as_deref(), Some("sampler"));
}

#[test]
fn v315_script_roundtrip_ack_observed() {
    let mut app = headless_app("v315rt");
    let b = structured(&mut app, "instrument.bind", json!({"track": 0, "instrument": "tri_osc"}));
    assert_eq!(b["status"], "bound");
    assert_eq!(b["track"], json!(0));
    assert!(b["status_line"].as_str().is_some_and(|s| s.contains("track 1")), "GUI echo rides along: {b}");
    // The echo IS the observed re-read (same row the list tool returns).
    assert_eq!(row(&mut app, 0)["binding"], json!("tri_osc"));
    // A second script synth swaps cleanly (params reset like the GUI path).
    let b2 = structured(&mut app, "instrument.bind", json!({"track": 0, "instrument": "fm"}));
    assert_eq!(b2["status"], "bound");
    assert_eq!(b2["instrument"]["binding"], json!("fm"));
    let cfg: Config = serde_json::from_str(&cfg_text()).unwrap();
    assert_eq!(cfg.track_synth[0].as_deref(), Some("fm"));
}

#[test]
fn v315_rebind_active_is_noop() {
    let mut app = headless_app("v315noop");
    structured(&mut app, "instrument.bind", json!({"track": 0, "instrument": "tri_osc"}));
    let again = structured(&mut app, "instrument.bind", json!({"track": 0, "instrument": "tri_osc"}));
    assert_eq!(again["status"], "already_bound", "re-bind must not reset params: {again}");
    assert_eq!(again["instrument"]["binding"], json!("tri_osc"));
}

// ── R4: hosted plugin instruments load async ─────────────────────────────

#[test]
fn v315_plugin_binding_loads_async() {
    let mut app = headless_app("v315vst");
    mark_scanned(&mut app, vec![fake_vsti("FakeSynth", "/nonexistent/fake-synth.vst3")]);
    // Bind by NAME: the async load starts (never a synchronous freeze).
    let b = structured(&mut app, "instrument.bind", json!({"track": 0, "instrument": "FakeSynth"}));
    assert_eq!(b["status"], "loading", "{b}");
    assert_eq!(b["instrument"]["status"], "loading");
    assert_eq!(
        b["instrument"]["binding"],
        json!("vst3:/nonexistent/fake-synth.vst3"),
        "the picker's stem encoding is what persists: {b}"
    );
    assert!(b["note"].as_str().unwrap().contains("poll instrument.list"));
    // Bind by the exact `bind` string round-trips the same stem.
    let b2 = structured(&mut app, "instrument.bind", json!({
        "track": 1, "instrument": "vst3:/nonexistent/fake-synth.vst3"
    }));
    assert_eq!(b2["status"], "loading");
    // The path never loads: the row honestly walks to "failed" — and the
    // binding persists anyway (the picker never hides a broken-but-chosen
    // synth; v17 law).
    pump_vst(&mut app);
    let f = row(&mut app, 0);
    assert_eq!(f["status"], "failed", "failed load is visible, never silent: {f}");
    assert_eq!(f["live"], json!(false));
    let cfg: Config = serde_json::from_str(&cfg_text()).unwrap();
    assert_eq!(cfg.track_synth[0].as_deref(), Some("vst3:/nonexistent/fake-synth.vst3"));
    // A failed row is unbindable like any other.
    let u = structured(&mut app, "instrument.unbind", json!({"track": 0}));
    assert_eq!(u["status"], "unbound");
    assert_eq!(u["instrument"]["status"], "none");
}

/// t_46b72cd4: the shared `vst2-gui` lane is ONE thread — a long job ahead
/// of a bind (in the full suite: a sibling pin's real-folder plugin scan)
/// starves the pin's pump budget. A busy lane must not read as "bind never
/// landed": after the lane settles the very same bind lands.
#[test]
fn v315_async_bind_waits_out_a_busy_gui_lane() {
    let mut app = headless_app("v315busy");
    mark_scanned(&mut app, vec![fake_vsti("FakeSynth", "/nonexistent/fake-synth.vst3")]);
    crate::vsthost::post(|| std::thread::sleep(std::time::Duration::from_millis(600)));
    structured(&mut app, "instrument.bind", json!({"track": 0, "instrument": "FakeSynth"}));
    // A 200 ms budget is far shorter than the 600 ms the lane is busy: only
    // a pump that SETTLES the lane first (the bind is queued ahead of the
    // marker) can land inside it. Unsettled, this panics like the flake did.
    pump_vst_polls(&mut app, 8);
    assert_eq!(row(&mut app, 0)["status"], "failed", "{:?}", row(&mut app, 0));
}

// ── R5: unbind ────────────────────────────────────────────────────────────

#[test]
fn v315_unbind_roundtrip() {
    let mut app = headless_app("v315unb");
    structured(&mut app, "instrument.bind", json!({"track": 0, "instrument": "sampler"}));
    let u = structured(&mut app, "instrument.unbind", json!({"track": 0}));
    assert_eq!(u["status"], "unbound");
    assert_eq!(u["was"]["binding"], json!("sampler"), "ack carries the observed pre-state");
    assert_eq!(u["instrument"]["binding"], serde_json::Value::Null);
    assert_eq!(u["instrument"]["status"], "none");
    let cfg: Config = serde_json::from_str(&cfg_text()).unwrap();
    assert_eq!(cfg.track_synth[0], None, "the unbind persisted");
    // Honest no-op afterwards.
    let u2 = structured(&mut app, "instrument.unbind", json!({"track": 0}));
    assert_eq!(u2["status"], "already_unbound");
}

#[test]
fn v315_unbind_supersedes_pending_load() {
    let mut app = headless_app("v315sup");
    mark_scanned(&mut app, vec![fake_vsti("FakeSynth", "/nonexistent/fake-synth.vst3")]);
    structured(&mut app, "instrument.bind", json!({"track": 0, "instrument": "FakeSynth"}));
    assert!(app.vst_synth_open[0].is_some(), "load armed");
    structured(&mut app, "instrument.unbind", json!({"track": 0}));
    assert!(app.vst_synth_open[0].is_none(), "unbind superseded the in-flight load");
    pump_vst(&mut app); // nothing to pump — the assertion is that it returns
    assert_eq!(row(&mut app, 0)["status"], "none", "the late verdict cannot resurrect the bind: {:?}", row(&mut app, 0));
}

// ── R6: refusals are typed ────────────────────────────────────────────────

#[test]
fn v315_refusals_typed() {
    let mut app = headless_app("v315ref");
    let e = is_error(&mut app, "instrument.bind", json!({"track": 0, "instrument": "chorus"}));
    assert_eq!(e["error"], "wrong_kind");
    assert!(e["message"].as_str().unwrap().contains("chain.pick"), "names the route: {e}");
    // Hermetic scan state: an unknown name is `busy` while a plugin scan is
    // in flight and `not_found` only once one has landed. headless_app
    // sandboxes HOME but the scan still walks /usr/lib/{vst3,clap}, so on a
    // loaded host the self-started scan outlasted resolve's 2 s wait and this
    // answered `busy` (flaked 1/8 solo). Settle the scan to "landed, nothing
    // installed" first; the busy side has its own pin below.
    mark_scanned(&mut app, Vec::new());
    let e = is_error(&mut app, "instrument.bind", json!({"track": 0, "instrument": "nope-synth"}));
    assert_eq!(e["error"], "not_found");
    let e = is_error(&mut app, "instrument.bind", json!({"track": 99, "instrument": "piano"}));
    assert_eq!(e["error"], "out_of_range");
    let e = is_error(&mut app, "instrument.bind", json!({"track": 0}));
    assert_eq!(e["error"], "invalid_params");
    // A scan-error instrument entry names the failure.
    let mut broken = fake_vsti("BrokenSynth", "/nonexistent/broken.vst3");
    broken.error = Some("no vst3 entry".into());
    mark_scanned(&mut app, vec![broken]);
    let e = is_error(&mut app, "instrument.bind", json!({"track": 0, "instrument": "BrokenSynth"}));
    assert_eq!(e["error"], "wrong_kind");
    assert!(e["message"].as_str().unwrap().contains("no vst3 entry"), "{e}");
    // An effect plugin (instrument=false) points at chain.pick.
    let mut fx = fake_vsti("FakeVerb", "/nonexistent/fake-verb.vst3");
    fx.instrument = false;
    mark_scanned(&mut app, vec![fx]);
    let e = is_error(&mut app, "instrument.bind", json!({"track": 0, "instrument": "FakeVerb"}));
    assert_eq!(e["error"], "wrong_kind");
    assert!(e["message"].as_str().unwrap().contains("chain.pick"), "{e}");
    // Every refusal is total: nothing bound, nothing persisted.
    assert!(app.vst_synth_open.iter().all(|s| s.is_none()));
    let cfg: Config = serde_json::from_str(&cfg_text()).unwrap();
    assert!(cfg.track_synth.iter().all(|s| s.is_none()));
}

/// v660: the two sides of the unknown-name contract, deterministically —
/// scan in flight => retryable `busy`; scan landed => `not_found`.
#[test]
fn v660_unknown_instrument_busy_while_scan_in_flight_then_not_found() {
    let mut app = headless_app("v660scan");
    let (tx, rx) = std::sync::mpsc::channel();
    app.vst_scan_rx = Some(rx);
    let e = is_error(&mut app, "instrument.bind", json!({"track": 0, "instrument": "nope-synth"}));
    assert_eq!(e["error"], "busy", "in-flight scan is retryable, never not_found: {e}");
    tx.send(Vec::new()).unwrap();
    let e = is_error(&mut app, "instrument.bind", json!({"track": 0, "instrument": "nope-synth"}));
    assert_eq!(e["error"], "not_found", "landed scan, unknown name: {e}");
}

// ── R7: the read-only latch ───────────────────────────────────────────────

#[test]
fn v315_read_only_latch() {
    let mut app = headless_app("v315latch");
    app.mcp_read_only = true;
    for (tool, args) in [
        ("instrument.bind", json!({"track": 0, "instrument": "piano"})),
        ("instrument.unbind", json!({"track": 0})),
    ] {
        let r = call(&mut app, tool, args);
        assert_eq!(r["error"]["code"], json!(-32003), "{tool} refused while latched: {r}");
    }
    // Reads survive the latch (the list still answers).
    let l = structured(&mut app, "instrument.list", json!({}));
    assert!(!l["scripts"].as_array().unwrap().is_empty());
}

// ── R8: the GUI seam is unchanged (source pin) ────────────────────────────

#[test]
fn v315_gui_seam_still_opens_editor_flag() {
    let srcs = include_str!("../../ui.rs");
    let prod = &srcs[..srcs.find("\nmod tests").expect("mod tests anchor")];
    // The picker click path routes through the SAME seam MCP uses, with
    // the auto-GUI flag true (v0.10 standard), and the opt seam refuses a
    // silent default: the flag is an explicit argument.
    let click = prod
        .find("fn set_track_synth_stem(&mut self")
        .expect("picker seam");
    let region = &prod[click..click + 700];
    assert!(
        region.contains("self.set_track_synth_stem_opt(t, stem, is_vst);"),
        "the ♪ click still passes the auto-GUI flag: {region}"
    );
    let opt = prod
        .find("fn set_track_synth_stem_opt(&mut self")
        .expect("opt seam");
    let region = &prod[opt..opt + 2500];
    assert!(
        region.contains("self.rebuild_track_synth_bind(t, is_vst && open_gui_on_land);"),
        "the flag gates the landing auto-open"
    );
}
