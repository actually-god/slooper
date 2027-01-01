//! v405 pins — the `.slscript` runner core (card t_187e5ab5).
//!
//! Pins drive the REAL dispatcher through [`InProcess`] (`rpc::dispatch`)
//! and read the final state back through the app tables AND the MCP
//! getters. Requirement -> pin map:
//! ~/.hermes/cache/scratch/slooper-v405/REQUIREMENTS.md.

use std::collections::BTreeMap;

use serde_json::{json, Value};

use crate::mcp::rpc;
use crate::mcp::script::*;
use crate::arrange::Clip;
use crate::ui::{headless_app, App};

/// The in-process transport: the REAL dispatcher on a live `App`. Lives with
/// the pins (v860): production scripts reach the app over
/// `script_cli::HttpTransport`; nothing outside tests constructs this.
pub(crate) struct InProcess<'a>(pub &'a mut App);

impl Transport for InProcess<'_> {
    fn send(&mut self, req: &Value) -> Result<Value, TransportError> {
        rpc::dispatch(req, self.0).ok_or_else(|| TransportError::Failed("the dispatcher returned no reply".into()))
    }
}

fn no_vars() -> BTreeMap<String, Value> {
    BTreeMap::new()
}

fn add_audio(app: &mut App, name: &str, len: usize) -> u32 {
    let id = app.assets.len() as u32;
    let data: std::sync::Arc<[f32]> = vec![0.25f32; len].into();
    app.assets.push(crate::assets::Asset::audio(
        id,
        name.into(),
        std::path::PathBuf::from("/tmp").join(format!("v405-{name}.wav")),
        data,
        false,
    ));
    id
}

/// Run `text` on `app` through the real dispatcher.
fn go(app: &mut App, text: &str, vars: &BTreeMap<String, Value>, max: Mode) -> Report {
    let script = parse(text).unwrap_or_else(|e| panic!("script must parse: {e:?}"));
    let tools = app.mcp_tools.clone();
    run(&script, &tools, vars, max, &mut InProcess(app))
}

/// The 5-call script of the card's acceptance: mixer set, clip move,
/// automation add (+ a second mixer set and an observed read).
const FIVE: &str = r##"# v405 acceptance script — comments and blank lines are ignored

{"slscript":1,"mode":"write","name":"five","vars":{"vol":90,"to":4321}}
{"call":"mixer.set","args":{"track":0,"control":"vol","value":"$vol"},"as":"m","expect":[{"path":"row.vol","eq":90}]}
{"call":"mixer.set","args":{"track":2,"control":"pan","value":100}}
{"call":"clips.move","args":{"track":0,"lane":0,"index":0,"position":"$to"},"as":"mv","expect":[{"path":"clip.position","eq":4321}]}
{"call":"automation.write","args":{"name":"swell","target":"track.vol","track":1,"position":9600,"nodes":[{"t":0,"v":0.2},{"t":24000,"v":1.5,"c":0.5},{"t":48000,"v":1.0}]},"as":"aw"}
{"call":"mixer.get","args":{"track":0},"expect":[{"path":"vol","eq":90}]}
{"assert":[{"ref":"$mv.clip.position","eq":4321},{"ref":"$aw.overwrote","eq":false}]}
"##;

fn five_app(tag: &str) -> App {
    let mut app = headless_app(tag);
    app.sample_rate = 48_000;
    let a = add_audio(&mut app, "five", 48_000);
    let mut c = Clip::new(a, 0);
    c.play_len = Some(1_000);
    app.arr.insert(0, 0, c);
    app
}

#[test]
fn v405_script_five_calls_through_real_dispatcher_final_state_and_call_log() {
    let mut app = five_app("v405five");
    let n_assets = app.assets.len();
    let r = go(&mut app, FIVE, &no_vars(), Mode::Write);
    assert_eq!(r.exit, ExitCode::Ok, "{:?}", r.error);
    assert!(r.error.is_none());
    // Ordered call log: (source line, tool) — comment/blank lines count.
    assert_eq!(
        r.calls(),
        vec![
            (4, "mixer.set".to_string()),
            (5, "mixer.set".to_string()),
            (6, "clips.move".to_string()),
            (7, "automation.write".to_string()),
            (8, "mixer.get".to_string()),
        ]
    );
    // Final state — through the app tables the dispatcher really wrote.
    assert_eq!(app.arr.tracks[0].lanes[0].clips[0].pos, 4_321, "clip moved");
    assert_eq!(app.assets.len(), n_assets + 1, "automation asset created");
    let g = crate::mcp::testkit::structured(&mut app, "mixer.get", json!({"track": 0}));
    assert_eq!(g["vol"], json!(90), "$vol substituted as a NUMBER: {g}");
    let l = crate::mcp::testkit::structured(&mut app, "mixer.list", json!({}));
    assert_eq!(l["tracks"][2]["pan"], json!(100));
    // The log: header + 5 call records + 1 assert + done; seq is sequential.
    let log = r.render(LogMode::Full);
    let rows: Vec<Value> = log.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(rows.len(), 1 + 5 + 1 + 1, "{log}");
    assert_eq!(rows[0]["vars"], json!({"to": 4321, "vol": 90}));
    for (i, row) in rows[1..=6].iter().enumerate() {
        assert_eq!(row["seq"], json!(i + 1));
    }
    assert_eq!(rows[1]["args"]["value"], json!(90), "args are logged RESOLVED");
    assert_eq!(rows[7], json!({"done": true, "exit": 0, "steps": 6}));
    assert_eq!(r.steps, 6);
    // The runner issued sequential ids 1..n: the same call log by hand.
    assert!(!log.contains("token"));
}

#[test]
fn v405_script_determinism_two_runs_byte_identical_logs() {
    // Same script + vars + project => the same bytes, in every log shape.
    let mut a = five_app("v405det");
    let ra = go(&mut a, FIVE, &no_vars(), Mode::Write);
    let mut b = five_app("v405det");
    let rb = go(&mut b, FIVE, &no_vars(), Mode::Write);
    for m in [LogMode::Full, LogMode::Calls, LogMode::None] {
        assert_eq!(ra.render(m), rb.render(m), "log shape {m:?}");
    }
    assert!(!ra.render(LogMode::Calls).contains("\"result\""), "calls log = pure call stream");
    // The REQUEST stream is identical too: a recording transport sees the
    // same bytes twice, with ids 1..n and sorted keys.
    struct Rec<'a>(&'a mut App, Vec<String>);
    impl Transport for Rec<'_> {
        fn send(&mut self, req: &Value) -> Result<Value, TransportError> {
            self.1.push(req.to_string());
            rpc::dispatch(req, self.0).ok_or(TransportError::Failed("none".into()))
        }
    }
    let script = parse(FIVE).unwrap();
    let mut streams = Vec::new();
    for _ in 0..2 {
        let mut app = five_app("v405det2");
        let tools = app.mcp_tools.clone();
        let mut t = Rec(&mut app, Vec::new());
        let r = run(&script, &tools, &no_vars(), Mode::Write, &mut t);
        assert_eq!(r.exit, ExitCode::Ok);
        streams.push(t.1);
    }
    assert_eq!(streams[0], streams[1]);
    assert_eq!(streams[0].len(), 5);
    assert!(streams[0][0].starts_with(r#"{"id":1,"jsonrpc":"2.0","method":"tools/call""#), "{}", streams[0][0]);
    assert!(streams[0][4].starts_with(r#"{"id":5,"#));
}

#[test]
fn v405_script_failing_call_stops_with_nonzero_exit_and_the_failing_line() {
    let mut app = five_app("v405fail");
    let text = r##"{"slscript":1,"mode":"write"}
{"call":"mixer.set","args":{"track":0,"control":"vol","value":70}}
# the next line is out of range (0..=127)
{"call":"mixer.set","args":{"track":0,"control":"vol","value":300}}
{"call":"mixer.set","args":{"track":0,"control":"pan","value":10}}
"##;
    let r = go(&mut app, text, &no_vars(), Mode::Write);
    assert_eq!(r.exit, ExitCode::CallFailed);
    assert_eq!(r.exit.code(), 1);
    let e = r.error.clone().expect("failing line reported");
    assert_eq!(e.line, 4, "the failing SOURCE line (comments count)");
    assert!(e.message.contains("out_of_range"), "{}", e.message);
    assert_eq!(e.render("x.slscript"), format!("error: x.slscript:4: {}", e.message));
    // Stopped: line 5 never ran; line 2 did.
    assert_eq!(r.calls().len(), 2);
    let g = crate::mcp::testkit::structured(&mut app, "mixer.get", json!({"track": 0}));
    assert_eq!(g["vol"], json!(70), "refusals never write");
    assert_ne!(g["pan"], json!(10), "the step after the failure never ran");
    let last: Value = serde_json::from_str(r.render(LogMode::Full).lines().rev().nth(1).unwrap()).unwrap();
    assert_eq!((last["ok"].clone(), last["error"]["kind"].clone()), (json!(false), json!("out_of_range")));
    assert!(r.render(LogMode::None).contains("\"exit\":1"));
    // `optional` tolerates a domain failure and the script continues.
    let opt = text.replace(
        r#"{"call":"mixer.set","args":{"track":0,"control":"vol","value":300}}"#,
        r#"{"call":"mixer.set","args":{"track":0,"control":"vol","value":300},"optional":true}"#,
    );
    let r = go(&mut app, &opt, &no_vars(), Mode::Write);
    assert_eq!(r.exit, ExitCode::Ok, "{:?}", r.error);
    assert_eq!(r.calls().len(), 3);
}

#[test]
fn v405_script_expect_assert_failures_exit_6() {
    let mut app = five_app("v405exp");
    let bad_expect = r#"{"slscript":1,"mode":"write"}
{"call":"mixer.set","args":{"track":0,"control":"vol","value":50},"expect":[{"path":"row.vol","eq":51}]}
{"call":"mixer.set","args":{"track":0,"control":"vol","value":60}}
"#;
    let r = go(&mut app, bad_expect, &no_vars(), Mode::Write);
    assert_eq!((r.exit, r.error.as_ref().unwrap().line), (ExitCode::Expect, 2));
    assert_eq!(r.calls().len(), 1, "stopped at the failed expect");
    let bad_assert = r#"{"slscript":1,"mode":"read"}
{"call":"mixer.get","args":{"track":0},"as":"g"}
{"assert":[{"ref":"$g.vol","gt":200}]}
{"call":"mixer.get","args":{"track":1}}
"#;
    let r = go(&mut app, bad_assert, &no_vars(), Mode::Write);
    assert_eq!((r.exit, r.error.as_ref().unwrap().line), (ExitCode::Expect, 3));
    assert_eq!(r.calls().len(), 1);
    // A capture path that does not exist is a step failure, not a panic.
    let absent = r#"{"slscript":1,"mode":"read"}
{"call":"mixer.get","args":{"track":0},"as":"g"}
{"call":"mixer.get","args":{"track":"$g.nope"}}
"#;
    let r = go(&mut app, absent, &no_vars(), Mode::Read);
    assert_eq!((r.exit, r.error.as_ref().unwrap().line), (ExitCode::Expect, 3));
    // Operators: gte/lte/ne/exists all pass on a true statement.
    let ok = r#"{"slscript":1,"mode":"read"}
{"call":"mixer.get","args":{"track":0},"as":"g","expect":[{"path":"vol","gte":0},{"path":"vol","lte":127},{"path":"vol","ne":-1},{"path":"nope","exists":false},{"path":"vol","exists":true}]}
"#;
    assert_eq!(go(&mut app, ok, &no_vars(), Mode::Read).exit, ExitCode::Ok);
}

#[test]
fn v405_script_validation_failures_exit_2_and_execute_nothing() {
    let mut app = five_app("v405val");
    let before = crate::mcp::testkit::structured(&mut app, "mixer.get", json!({"track": 0}));
    // Each: (script tail, expected message fragment, expected line).
    let cases: [(&str, &str, usize); 7] = [
        // a good write FIRST, then the typo: nothing may run.
        (r#"{"call":"nope.tool","args":{}}"#, "unknown tool", 3),
        (r#"{"call":"mixer.set","args":{"track":0,"value":5}}"#, "requires the argument `control`", 3),
        (r#"{"call":"mixer.set","args":{"track":"zero","control":"vol","value":5}}"#, "must be integer", 3),
        (r#"{"call":"project.save","args":{}}"#, "tool but the script header declares mode", 3),
        (r#"{"call":"settings.set","args":{"name":"mcp_read_only","value":false}}"#, "may not change `mcp_read_only`", 3),
        (r#"{"call":"mixer.set","args":{"track":0,"control":"vol","value":"$ghost"}}"#, "unknown variable `$ghost`", 3),
        (r#"{"call":"mixer.set","args":{"track":0,"control":"vol","value":"${ghost}"}}"#, "unknown variable `$ghost`", 3),
    ];
    for (tail, frag, line) in cases {
        let text = format!(
            "{{\"slscript\":1,\"mode\":\"write\"}}\n{}\n{tail}\n",
            r#"{"call":"mixer.set","args":{"track":0,"control":"vol","value":1}}"#
        );
        let r = go(&mut app, &text, &no_vars(), Mode::Write);
        assert_eq!(r.exit, ExitCode::Invalid, "{tail}");
        let e = r.error.clone().unwrap();
        assert!(e.message.contains(frag), "{tail}: {}", e.message);
        assert_eq!(e.line, line, "{tail}");
        assert!(r.calls().is_empty(), "NOTHING executes when validation fails: {tail}");
    }
    let after = crate::mcp::testkit::structured(&mut app, "mixer.get", json!({"track": 0}));
    assert_eq!(before, after, "no half-applied project");
    // Parse-level errors carry their line too.
    for (text, line) in [
        ("{\"slscript\":1,\"mode\":\"write\"}\n{not json}\n", 2),
        ("{\"call\":\"core.echo\"}\n", 1),
        ("{\"slscript\":1}\n", 1),
        ("{\"slscript\":1,\"mode\":\"god\"}\n", 1),
        ("{\"slscript\":1,\"mode\":\"read\"}\n[1]\n", 2),
        ("{\"slscript\":1,\"mode\":\"read\"}\n{\"call\":\"core.echo\",\"surprise\":1}\n", 2),
        ("{\"slscript\":1,\"mode\":\"read\"}\n{\"call\":\"core.echo\",\"set\":\"x\"}\n", 2),
    ] {
        let e = parse(text).unwrap_err();
        assert_eq!((e.exit, e.line), (ExitCode::Invalid, line), "{text}");
    }
    assert!(parse("# only a comment\n").is_err(), "no header = invalid");
    // Mode ladders: --max-mode caps the invoker regardless of the header.
    let destructive = "{\"slscript\":1,\"mode\":\"destructive\"}\n{\"call\":\"clips.delete\",\"args\":{\"track\":0,\"lane\":0,\"index\":0}}\n";
    let r = go(&mut app, destructive, &no_vars(), Mode::Write);
    assert_eq!(r.exit, ExitCode::Invalid);
    assert!(r.error.unwrap().message.contains("--max-mode"));
    assert_eq!(app.arr.tracks[0].lanes[0].clips.len(), 1, "capped: the clip survives");
    let r = go(&mut app, destructive, &no_vars(), Mode::Destructive);
    assert_eq!(r.exit, ExitCode::Ok, "{:?}", r.error);
    assert_eq!(app.arr.tracks[0].lanes[0].clips.len(), 0);
}

#[test]
fn v405_script_read_only_latch_exit_4_and_transport_exits() {
    let mut app = five_app("v405latch");
    app.mcp_read_only = true;
    let w = "{\"slscript\":1,\"mode\":\"write\"}\n{\"call\":\"mixer.set\",\"args\":{\"track\":0,\"control\":\"vol\",\"value\":9}}\n";
    let r = go(&mut app, w, &no_vars(), Mode::Write);
    assert_eq!((r.exit, r.error.as_ref().unwrap().line), (ExitCode::Latched, 2));
    app.mcp_read_only = false;
    // Scripted transports: refusals map to the documented codes, and a
    // -32002 is NEVER retried (the command is still queued app-side).
    struct Fixed(Vec<Result<Value, TransportError>>, usize);
    impl Transport for Fixed {
        fn send(&mut self, _req: &Value) -> Result<Value, TransportError> {
            self.1 += 1;
            self.0.remove(0)
        }
    }
    let tools = app.mcp_tools.clone();
    let script = parse("{\"slscript\":1,\"mode\":\"read\"}\n{\"call\":\"core.echo\",\"args\":{\"text\":\"a\"}}\n{\"call\":\"core.echo\",\"args\":{\"text\":\"b\"}}\n").unwrap();
    let rpc_err = |c: i64| Ok(json!({"jsonrpc":"2.0","id":1,"error":{"code":c,"message":"m"}}));
    for (reply, exit) in [
        (rpc_err(-32002), ExitCode::Transport),
        (rpc_err(-32000), ExitCode::Transport),
        (rpc_err(-32003), ExitCode::Latched),
        (rpc_err(-32602), ExitCode::CallFailed),
        (Ok(json!({"jsonrpc":"2.0","id":1})), ExitCode::Transport),
        (Err(TransportError::NoInstance("no endpoint".into())), ExitCode::NoInstance),
        (Err(TransportError::Failed("reset".into())), ExitCode::Transport),
    ] {
        let mut t = Fixed(vec![reply.clone(), reply], 0);
        let r = run(&script, &tools, &no_vars(), Mode::Write, &mut t);
        assert_eq!(r.exit, exit);
        assert_eq!(t.1, 1, "exactly ONE request: the first failure stops the run (no retry)");
    }
}

#[test]
fn v405_script_variables_captures_and_interpolation() {
    let mut app = five_app("v405vars");
    let text = r##"{"slscript":1,"mode":"read","vars":{"who":"world","n":2}}
{"call":"core.echo","args":{"text":"hello ${who} x${n} $$5"},"as":"e","expect":[{"path":"echo","eq":"hello world x2 $5"}]}
{"set":"copy","value":"$e.echo"}
{"call":"core.echo","args":{"text":"$copy"},"expect":[{"path":"echo","eq":"hello world x2 $5"}]}
{"call":"clips.list","args":{},"as":"cl"}
{"call":"mixer.get","args":{"track":"$cl.tracks.0.track"},"expect":[{"path":"track","eq":0}]}
"##;
    let r = go(&mut app, text, &no_vars(), Mode::Read);
    assert_eq!(r.exit, ExitCode::Ok, "{:?}", r.error);
    // `--var` overrides a declared default; an undeclared one is a usage error.
    let mut v = no_vars();
    v.insert("who".into(), json!("moon"));
    let t2 = text.replace("hello world", "hello moon");
    let r = go(&mut app, &t2, &v, Mode::Read);
    assert_eq!(r.exit, ExitCode::Ok, "{:?}", r.error);
    assert!(r.render(LogMode::Full).lines().next().unwrap().contains("\"who\":\"moon\""), "--var echoed in the header");
    v.insert("typo".into(), json!(1));
    assert_eq!(go(&mut app, text, &v, Mode::Read).exit, ExitCode::Invalid);
}

#[test]
fn v405_script_dry_run_plan_is_offline_and_mutates_nothing() {
    let app = five_app("v405plan");
    let tools = app.mcp_tools.clone();
    let s = parse(FIVE).unwrap();
    let p = plan(&s, &tools, &no_vars(), Mode::Write).unwrap();
    assert_eq!(p.steps.len(), 5);
    assert_eq!(p.mode_required, Mode::Write);
    assert_eq!(
        p.steps.iter().map(|s| (s.seq, s.line, s.tool.as_str(), s.mode)).collect::<Vec<_>>(),
        vec![
            (1, 4, "mixer.set", Mode::Write),
            (2, 5, "mixer.set", Mode::Write),
            (3, 6, "clips.move", Mode::Write),
            (4, 7, "automation.write", Mode::Write),
            (5, 8, "mixer.get", Mode::Read),
        ]
    );
    assert_eq!(p.steps[0].args["value"], json!(90), "static vars resolve in the plan");
    let out = p.render();
    assert_eq!(out.lines().count(), 7);
    assert!(out.lines().last().unwrap().contains("\"mode_required\":\"write\""));
    assert_eq!(out, plan(&s, &tools, &no_vars(), Mode::Write).unwrap().render(), "plans are deterministic");
    // A reference that depends on a live result prints as <$name.path>.
    let dep = "{\"slscript\":1,\"mode\":\"read\"}\n{\"call\":\"clips.list\",\"args\":{},\"as\":\"cl\"}\n{\"call\":\"mixer.get\",\"args\":{\"track\":\"$cl.tracks.0.track\"}}\n";
    let p = plan(&parse(dep).unwrap(), &tools, &no_vars(), Mode::Read).unwrap();
    assert_eq!(p.steps[1].args["track"], json!("<$cl.tracks.0.track>"));
    // Mode ladder in the plan; the project was never touched.
    let destr = "{\"slscript\":1,\"mode\":\"destructive\"}\n{\"call\":\"clips.delete\",\"args\":{\"track\":0,\"lane\":0,\"index\":0}}\n";
    let p = plan(&parse(destr).unwrap(), &tools, &no_vars(), Mode::Destructive).unwrap();
    assert_eq!((p.mode_required, p.steps[0].idempotent), (Mode::Destructive, false));
    assert_eq!(app.arr.tracks[0].lanes[0].clips.len(), 1);
}

#[test]
fn v405_script_parse_accepts_crlf_bom_and_ignores_comments_and_notes() {
    let text = "\u{feff}# lead comment\r\n\r\n{\"slscript\":1,\"mode\":\"read\",\"name\":\"win\"}\r\n  # indented comment\r\n{\"note\":\"hello\"}\r\n{\"call\":\"core.echo\",\"args\":{\"text\":\"x\"}}\r\n";
    let s = parse(text).unwrap();
    assert_eq!((s.header.name.as_str(), s.steps.len()), ("win", 1));
    assert_eq!(s.steps[0].no, 6, "line numbers count comments, blanks and notes");
}

#[test]
fn v405_script_runner_source_never_pokes_state_around_the_dispatcher() {
    // The seam law (S4): the script layer reaches the app ONLY through
    // `Transport`; the one in-process impl (`InProcess`, this file) calls `rpc::dispatch`.
    let src = include_str!("../script.rs");
    let code = src; // script.rs holds no test code (v860: InProcess moved here)
    let live: Vec<&str> = code.lines().filter(|l| !l.trim_start().starts_with("//")).collect();
    let joined = live.join("\n");
    assert_eq!(joined.matches("rpc::dispatch(").count(), 0, "the runner never calls the dispatcher itself; the test transport above is the one in-process site");
    assert_eq!(joined.matches("sleeper.sleep_ms(").count(), 1, "exactly one pacing site, through the injected sleeper");
    for banned in ["app.arr", "app.assets", ".execute(", "SystemTime", "Instant::now", "std::env::var", "thread::sleep", "std::fs"] {
        assert!(!joined.contains(banned), "script.rs must not use `{banned}`");
    }
}

// ── v417: `for…end` loops + `poll` steps (card t_3f1c49a6) ──────────────

const LOOP16: &str = r##"{"slscript":1,"mode":"write","name":"loop16"}
{"for":"i","range":[0,16]}
{"call":"mixer.set","args":{"track":0,"control":"vol","value":"$i"},"expect":[{"path":"row.vol","eq":"$i"}]}
{"end":true}
"##;

/// Records every request and returns canned structured replies: the poll
/// target answers `{"state":"busy"}` until `ready_after` attempts, then
/// `{"state":"done"}`.
struct Canned {
    reqs: Vec<String>,
    polls: u64,
    ready_after: u64,
}

impl Transport for Canned {
    fn send(&mut self, req: &Value) -> Result<Value, TransportError> {
        self.reqs.push(req.to_string());
        let state = if req["params"]["name"] == "mixer.get" {
            self.polls += 1;
            if self.polls >= self.ready_after { "done" } else { "busy" }
        } else {
            "n/a"
        };
        Ok(json!({"jsonrpc":"2.0","id":req["id"],"result":{"content":[{"type":"text","text":"ok"}],"structuredContent":{"state":state}}}))
    }
}

#[derive(Default)]
struct Naps(Vec<u64>);

impl Sleeper for Naps {
    fn sleep_ms(&mut self, ms: u64) {
        self.0.push(ms);
    }
}

const POLL: &str = r##"{"slscript":1,"mode":"read","name":"pollit"}
{"call":"core.echo","args":{"text":"before"}}
{"poll":"mixer.get","args":{"track":0},"until":[{"path":"state","eq":"done"}],"every_ms":250,"max":8,"as":"st"}
{"assert":[{"ref":"$st.state","eq":"done"}]}
{"call":"core.echo","args":{"text":"after"}}
"##;

fn run_canned(text: &str, ready_after: u64) -> (Report, Canned, Naps) {
    let app = headless_app("v417canned");
    let script = parse(text).unwrap();
    let mut t = Canned { reqs: Vec::new(), polls: 0, ready_after };
    let mut naps = Naps::default();
    let r = run_with_sleeper(&script, &app.mcp_tools, &no_vars(), Mode::Write, &mut t, &mut naps);
    (r, t, naps)
}

#[test]
fn v417_script_loop_range_expands_to_16_ordered_calls() {
    // Through the REAL dispatcher: i = 0..15 each sets the strip volume.
    let mut app = five_app("v417loop");
    let r = go(&mut app, LOOP16, &no_vars(), Mode::Write);
    assert_eq!(r.exit, ExitCode::Ok, "{:?}", r.error);
    let calls = r.calls();
    assert_eq!(calls.len(), 16, "0..16 = 16 calls");
    assert!(calls.iter().all(|(line, tool)| *line == 3 && tool == "mixer.set"), "body line is the SOURCE line");
    let vals: Vec<i64> = r
        .render(LogMode::Full)
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|v| v["call"] == "mixer.set")
        .map(|v| v["args"]["value"].as_i64().unwrap())
        .collect();
    assert_eq!(vals, (0..16).collect::<Vec<i64>>(), "index order");
    let seqs: Vec<u64> = r
        .render(LogMode::Calls)
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter_map(|v| v["seq"].as_u64())
        .collect();
    assert_eq!(seqs, (1..=16).collect::<Vec<u64>>(), "loop binds are silent: seq counts only real steps");
    let g = crate::mcp::testkit::structured(&mut app, "mixer.get", json!({"track": 0}));
    assert_eq!(g["vol"], json!(15), "final state = last iteration");
    assert!(r.render(LogMode::None).contains("\"steps\":16"));
}

#[test]
fn v417_script_loop_in_list_nested_and_var_substitution() {
    let text = r##"{"slscript":1,"mode":"read"}
{"for":"t","in":[2,0,1]}
{"for":"k","range":[0,2]}
{"call":"mixer.get","args":{"track":"$t"},"expect":[{"path":"vol","gte":0}]}
{"call":"core.echo","args":{"text":"t${t}k${k}"},"expect":[{"path":"echo","eq":"t${t}k${k}"}]}
{"end":true}
{"end":true}
{"for":"z","range":[3,3]}
{"call":"core.echo","args":{"text":"never"}}
{"end":true}
"##;
    let mut app = five_app("v417nest");
    let r = go(&mut app, text, &no_vars(), Mode::Read);
    assert_eq!(r.exit, ExitCode::Ok, "{:?}", r.error);
    assert_eq!(r.calls().len(), 12, "3 x 2 x (get + echo); the empty range runs nothing");
    let echoes: Vec<String> = r
        .render(LogMode::Full)
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|v| v["call"] == "core.echo")
        .map(|v| v["args"]["text"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(echoes, ["t2k0", "t2k1", "t0k0", "t0k1", "t1k0", "t1k1"], "`in` keeps list order; inner loop fastest");
    // The plan (dry-run) shows the expansion too, offline.
    let p = plan(&parse(text).unwrap(), &app.mcp_tools, &no_vars(), Mode::Read).unwrap();
    assert_eq!(p.steps.len(), 12);
    assert_eq!(p.steps[0].args["track"], json!(2));
    // Loop var does not leak a shadow: reuse of a header var / enclosing var is refused.
    for bad in [
        "{\"slscript\":1,\"mode\":\"read\",\"vars\":{\"i\":1}}\n{\"for\":\"i\",\"range\":[0,2]}\n{\"end\":true}\n",
        "{\"slscript\":1,\"mode\":\"read\"}\n{\"for\":\"i\",\"range\":[0,2]}\n{\"for\":\"i\",\"range\":[0,2]}\n{\"end\":true}\n{\"end\":true}\n",
    ] {
        assert_eq!(parse(bad).unwrap_err().exit, ExitCode::Invalid, "{bad}");
    }
}

#[test]
fn v417_script_loop_caps_refused_at_validation_exit_2() {
    let mut app = five_app("v417caps");
    let before = crate::mcp::testkit::structured(&mut app, "mixer.get", json!({"track": 0}));
    let hdr = "{\"slscript\":1,\"mode\":\"write\"}\n";
    let body = "{\"call\":\"mixer.set\",\"args\":{\"track\":0,\"control\":\"vol\",\"value\":1}}\n";
    let nest = |d: usize| {
        let mut s = String::from(hdr);
        for k in 0..d {
            s += &format!("{{\"for\":\"v{k}\",\"range\":[0,1]}}\n");
        }
        s += body;
        s += &"{\"end\":true}\n".repeat(d);
        s
    };
    assert!(parse(&nest(4)).is_ok(), "depth 4 is allowed");
    // (script, expected message fragment, expected line)
    let cases: Vec<(String, &str, usize)> = vec![
        (format!("{hdr}{{\"for\":\"i\",\"range\":[0,4097]}}\n{body}{{\"end\":true}}\n"), "at most 4096 iterations", 2),
        (format!("{hdr}{{\"for\":\"i\",\"in\":{}}}\n{body}{{\"end\":true}}\n", json!(vec![0; 4097])), "at most 4096 iterations", 2),
        (nest(5), "nest at most 4", 6),
        // 4096 x 3 body steps = 12 288 > 10 000 expanded steps (caught BEFORE cloning).
        (format!("{hdr}{{\"for\":\"i\",\"range\":[0,4096]}}\n{body}{body}{body}{{\"end\":true}}\n"), "exceeds 10000 steps", 2),
        // nested: each loop is within 4096 but the product explodes (reported on the OUTER for).
        (format!("{hdr}{{\"for\":\"a\",\"range\":[0,4096]}}\n{{\"for\":\"b\",\"range\":[0,4096]}}\n{body}{{\"end\":true}}\n{{\"end\":true}}\n"), "exceeds 10000 steps", 2),
        (format!("{hdr}{body}{{\"end\":true}}\n"), "without a matching `for`", 3),
        (format!("{hdr}{{\"for\":\"i\",\"range\":[0,2]}}\n{body}"), "never closed", 2),
        (format!("{hdr}{{\"for\":\"i\",\"range\":[2,0]}}\n{body}{{\"end\":true}}\n"), "start <= end", 2),
        (format!("{hdr}{{\"for\":\"i\"}}\n{body}{{\"end\":true}}\n"), "exactly one of", 2),
    ];
    for (text, frag, line) in &cases {
        let e = parse(text).expect_err(frag);
        assert_eq!((e.exit, e.line), (ExitCode::Invalid, *line), "{frag}: {}", e.message);
        assert!(e.message.contains(frag), "{frag}: {}", e.message);
    }
    // 10 000 expanded steps exactly is the ceiling (the body + the bind each count).
    let ok = format!("{hdr}{{\"for\":\"i\",\"range\":[0,2500]}}\n{body}{body}{body}{{\"end\":true}}\n");
    assert_eq!(parse(&ok).unwrap().steps.len(), 10_000);
    // Nothing executed on the caught cases, and a runner-level invalid script exits 2.
    let r = go_text_err(&mut app, &cases[0].0);
    assert_eq!(r, ExitCode::Invalid);
    let after = crate::mcp::testkit::structured(&mut app, "mixer.get", json!({"track": 0}));
    assert_eq!(before, after, "no half-applied project");
}

/// parse → exit code of the failure (parse errors never reach `run`).
fn go_text_err(_app: &mut App, text: &str) -> ExitCode {
    parse(text).unwrap_err().exit
}

#[test]
fn v417_script_poll_attempts_not_in_log_byte_identical() {
    let (r1, t1, n1) = run_canned(POLL, 1);
    let (r2, t2, n2) = run_canned(POLL, 5);
    assert_eq!((r1.exit, r2.exit), (ExitCode::Ok, ExitCode::Ok), "{:?} {:?}", r1.error, r2.error);
    // Different attempt counts (timing)…
    assert_eq!((t1.polls, t2.polls), (1, 5));
    assert_eq!(r1.poll_attempts, vec![(3, 1)]);
    assert_eq!(r2.poll_attempts, vec![(3, 5)]);
    assert_eq!((n1.0.len(), n2.0.len()), (0, 4), "slept between attempts only, never after the last");
    assert!(n2.0.iter().all(|ms| *ms == 250), "fixed every_ms pacing");
    // …byte-identical stdout log in every shape.
    for m in [LogMode::Full, LogMode::Calls, LogMode::None] {
        assert_eq!(r1.render(m), r2.render(m), "log shape {m:?}");
    }
    assert!(!r1.render(LogMode::Full).contains("attempt"), "attempts never in the log");
    // One logical step = one request id: the attempt count never shifts later ids.
    let ids = |t: &Canned| -> Vec<u64> {
        t.reqs.iter().map(|q| serde_json::from_str::<Value>(q).unwrap()["id"].as_u64().unwrap()).collect()
    };
    assert_eq!(ids(&t1), vec![1, 2, 3]);
    assert_eq!(ids(&t2), vec![1, 2, 2, 2, 2, 2, 3]);
    // The poll's final response is what the log records, and `as` captured it.
    let log = r2.render(LogMode::Full);
    let rec: Value = serde_json::from_str(log.lines().nth(2).unwrap()).unwrap();
    assert_eq!((rec["call"].clone(), rec["poll"].clone(), rec["result"]["state"].clone()), (json!("mixer.get"), json!(true), json!("done")));
}

#[test]
fn v417_script_poll_write_tool_refused_at_validation() {
    let mut app = five_app("v417pw");
    let before = crate::mcp::testkit::structured(&mut app, "mixer.get", json!({"track": 0}));
    let text = r##"{"slscript":1,"mode":"write"}
{"call":"mixer.set","args":{"track":0,"control":"vol","value":3}}
{"poll":"mixer.set","args":{"track":0,"control":"vol","value":4},"until":[{"path":"row.vol","eq":4}],"every_ms":10,"max":3}
"##;
    let r = go(&mut app, text, &no_vars(), Mode::Write);
    assert_eq!(r.exit, ExitCode::Invalid);
    let e = r.error.clone().unwrap();
    assert_eq!(e.line, 3);
    assert!(e.message.contains("only accepts READ tools"), "{}", e.message);
    assert!(r.calls().is_empty(), "validation failed before the first call (the earlier write never ran)");
    assert_eq!(before, crate::mcp::testkit::structured(&mut app, "mixer.get", json!({"track": 0})));
    // Malformed polls are parse errors with their line; an unbounded one is refused.
    for (tail, frag) in [
        (r#"{"poll":"mixer.get","args":{"track":0},"until":[{"path":"vol","gte":0}]}"#, "explicit \"max\""),
        (r#"{"poll":"mixer.get","args":{"track":0},"until":[{"path":"vol","gte":0}],"max":0}"#, "1..=1000"),
        (r#"{"poll":"mixer.get","args":{"track":0},"until":[{"path":"vol","gte":0}],"max":1001}"#, "1..=1000"),
        (r#"{"poll":"mixer.get","args":{"track":0},"until":[{"path":"vol","gte":0}],"max":3,"every_ms":10001}"#, "every_ms"),
        (r#"{"poll":"mixer.get","args":{"track":0},"until":[],"max":3}"#, "at least one condition"),
        (r#"{"poll":"mixer.get","args":{"track":0},"max":3}"#, "needs \"until\""),
        (r#"{"poll":"mixer.get","args":{"track":0},"until":[{"path":"vol","gte":0}],"max":3,"optional":true}"#, "unknown key"),
    ] {
        let e = parse(&format!("{{\"slscript\":1,\"mode\":\"read\"}}\n{tail}\n")).unwrap_err();
        assert_eq!((e.exit, e.line), (ExitCode::Invalid, 2), "{tail}");
        assert!(e.message.contains(frag), "{tail}: {}", e.message);
    }
    // A read poll still passes schema validation of its args (unknown tool refused).
    let e = go(&mut app, "{\"slscript\":1,\"mode\":\"read\"}\n{\"poll\":\"nope.tool\",\"until\":[{\"path\":\"a\",\"exists\":true}],\"max\":2}\n", &no_vars(), Mode::Read);
    assert_eq!((e.exit, e.error.unwrap().line), (ExitCode::Invalid, 2));
    // The plan marks polls.
    let p = plan(&parse(POLL).unwrap(), &app.mcp_tools, &no_vars(), Mode::Read).unwrap();
    assert!(p.render().contains("\"poll\":true"));
}

#[test]
fn v417_script_poll_exhaustion_exit_6_with_the_polls_line() {
    let (r, t, naps) = run_canned(POLL, 99);
    assert_eq!(r.exit, ExitCode::Expect);
    assert_eq!(r.exit.code(), 6);
    let e = r.error.clone().unwrap();
    assert_eq!(e.line, 3, "the poll's source line");
    assert!(e.message.contains("never held within max=8"), "{}", e.message);
    assert_eq!(t.polls, 8, "exactly `max` attempts");
    assert_eq!(naps.0.len(), 7, "no nap after the last attempt");
    assert_eq!(r.poll_attempts, vec![(3, 8)]);
    assert_eq!(e.render("p.slscript"), format!("error: p.slscript:3: {}", e.message));
    // Stopped there: the trailing echo never ran; the log carries the poll record + exit 6.
    assert_eq!(r.calls().len(), 2);
    let log = r.render(LogMode::Full);
    assert!(log.contains("poll_exhausted") && log.lines().last().unwrap().contains("\"exit\":6"), "{log}");
    assert!(!log.contains("\"attempts\"") && !log.contains("8 attempts"), "attempt count stays out of the log");
    // A transport failure mid-poll keeps its own exit code (never retried).
    struct Dead(u32);
    impl Transport for Dead {
        fn send(&mut self, _r: &Value) -> Result<Value, TransportError> {
            self.0 += 1;
            Err(TransportError::Failed("reset".into()))
        }
    }
    let app = headless_app("v417dead");
    let mut d = Dead(0);
    let r = run(&parse(POLL).unwrap(), &app.mcp_tools, &no_vars(), Mode::Read, &mut d);
    assert_eq!((r.exit, d.0), (ExitCode::Transport, 1));
}

#[test]
fn v417_script_poll_through_real_dispatcher_and_in_loop() {
    // A real read tool satisfied on attempt 1, polled once per loop iteration.
    let text = r##"{"slscript":1,"mode":"read"}
{"for":"t","range":[0,3]}
{"poll":"mixer.get","args":{"track":"$t"},"until":[{"path":"vol","gte":0}],"every_ms":5,"max":3,"as":"g"}
{"assert":[{"ref":"$g.vol","gte":0}]}
{"end":true}
"##;
    let mut app = five_app("v417real");
    let tools = app.mcp_tools.clone();
    let mut naps = Naps::default();
    let r = run_with_sleeper(&parse(text).unwrap(), &tools, &no_vars(), Mode::Read, &mut InProcess(&mut app), &mut naps);
    assert_eq!(r.exit, ExitCode::Ok, "{:?}", r.error);
    assert_eq!(r.calls().len(), 3);
    assert_eq!(r.poll_attempts, vec![(3, 1), (3, 1), (3, 1)]);
    assert!(naps.0.is_empty(), "a poll that holds immediately never sleeps");
}

// ── v426: the shipped example scripts (card t_0079bf17) ─────────────────
//
// `examples/scripts/*.slscript` are documentation that RUNS: this ONE pin
// executes every file against a headless app through the real dispatcher.
// It fails when a script (a) loses its what/inputs/determinism header,
// (b) names an MCP tool the live table does not have, (c) stops running
// green, or (d) stops producing the identical ordered call log twice.

/// The five scripts the card ships; a sixth file is welcome (it is run
/// too), but deleting one of these is a red pin.
const V426_EXPECTED: [&str; 5] = ["mixer-levels", "sections", "clip-arrange", "automation-lane", "export-stems"];

fn v426_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples").join("scripts")
}

/// `(stem, text)` for every `.slscript`, sorted by name.
fn v426_scripts() -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = std::fs::read_dir(v426_dir())
        .expect("examples/scripts exists")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "slscript"))
        .map(|p| (p.file_stem().unwrap().to_string_lossy().into_owned(), std::fs::read_to_string(&p).unwrap()))
        .collect();
    v.sort();
    v
}

/// Tool names a script's raw text mentions as `"call"` / `"poll"` values
/// (loop bodies included — they are plain lines before expansion).
fn v426_tool_names(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| l.starts_with('{'))
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter_map(|v| v.get("call").or_else(|| v.get("poll")).and_then(|t| t.as_str()).map(String::from))
        .collect()
}

/// Fixture every example runs against: 4+ tracks (headless default 16),
/// 48 kHz, one 1000-sample clip on track 0 and one on track 2.
fn v426_app(tag: &str) -> App {
    let mut app = five_app(tag);
    let a = add_audio(&mut app, "v426b", 48_000);
    let mut c = Clip::new(a, 0);
    c.play_len = Some(1_000);
    app.arr.insert(2, 0, c);
    app
}

/// Real sleeper for the `export.status` poll: the render runs on a worker
/// thread, so the attempts must be paced (bounded to 20 ms each).
struct V426Pace;

impl Sleeper for V426Pace {
    fn sleep_ms(&mut self, ms: u64) {
        std::thread::sleep(std::time::Duration::from_millis(ms.min(20)));
    }
}

fn v426_run(name: &str, text: &str, tag: &str, out: &std::path::Path) -> (Report, App) {
    let mut app = v426_app(tag);
    let script = parse(text).unwrap_or_else(|e| panic!("{name}: must parse: {e:?}"));
    let mut vars = no_vars();
    if name == "export-stems" {
        vars.insert("out".into(), json!(out.to_string_lossy()));
    }
    let tools = app.mcp_tools.clone();
    let r = run_with_sleeper(&script, &tools, &vars, Mode::Write, &mut InProcess(&mut app), &mut V426Pace);
    (r, app)
}

#[test]
fn v426_example_scripts_run_green_against_real_tools_and_are_deterministic() {
    let scripts = v426_scripts();
    let names: Vec<&str> = scripts.iter().map(|(n, _)| n.as_str()).collect();
    for want in V426_EXPECTED {
        assert!(names.contains(&want), "examples/scripts/{want}.slscript is missing (have {names:?})");
    }
    let live = headless_app("v426tools");
    let table: Vec<&str> = live.mcp_tools.iter().map(|t| t.name).collect();
    let out = std::env::temp_dir().join("sp-v426-stems");
    for (name, text) in &scripts {
        // (1) header comment: what / inputs / determinism.
        let head: Vec<&str> = text.lines().take_while(|l| l.trim_start().starts_with('#')).collect();
        for key in ["# what:", "# inputs:", "# determinism:"] {
            assert!(head.iter().any(|l| l.contains(key)), "{name}: header comment lacks `{key}`");
        }
        // (2) every tool it names exists — a precise message before the runner's own.
        let used = v426_tool_names(text);
        assert!(!used.is_empty(), "{name}: no call/poll lines found");
        for t in &used {
            assert!(table.contains(&t.as_str()), "{name}: references MCP tool `{t}`, which is not in the live tool table");
        }
        // (3) it runs green, twice, with the identical ordered call stream.
        let _ = std::fs::remove_dir_all(&out);
        std::fs::create_dir_all(&out).unwrap();
        let (r1, app1) = v426_run(name, text, "v426a", &out);
        assert_eq!(r1.exit, ExitCode::Ok, "{name}: {:?}", r1.error);
        assert!(r1.calls().len() >= 2, "{name}: ran {} calls", r1.calls().len());
        let _ = std::fs::remove_dir_all(&out);
        std::fs::create_dir_all(&out).unwrap();
        let (r2, _app2) = v426_run(name, text, "v426b", &out);
        assert_eq!(r2.exit, ExitCode::Ok, "{name} (2nd run): {:?}", r2.error);
        assert_eq!(r1.render(LogMode::Calls), r2.render(LogMode::Calls), "{name}: call stream differs between runs");
        // (4) per-script final state, read from the app the dispatcher mutated.
        let mut app1 = app1;
        match name.as_str() {
            "mixer-levels" => {
                for t in 0..4 {
                    let g = crate::mcp::testkit::structured(&mut app1, "mixer.get", json!({"track": t}));
                    assert_eq!((g["vol"].clone(), g["pan"].clone()), (json!(100), json!(64)), "mixer-levels track {t}: {g}");
                }
                assert_eq!(app1.master_midi, 110, "mixer-levels master");
            }
            "sections" => {
                let g = crate::mcp::testkit::structured(&mut app1, "transport.get", json!({}));
                assert_eq!((g["bpm"].clone(), g["bar"].clone(), g["loop"]["on"].clone()), (json!(120), json!(1), json!(true)), "{g}");
            }
            "clip-arrange" => {
                let clips = &app1.arr.tracks[0].lanes[0].clips;
                assert_eq!(clips.len(), 2, "split made two clips");
                let mut pos: Vec<u64> = clips.iter().map(|c| c.pos).collect();
                pos.sort_unstable();
                assert_eq!(pos, vec![0, 2000], "left half stays, right half moved");
            }
            "automation-lane" => {
                let l = crate::mcp::testkit::structured(&mut app1, "automation.list", json!({}));
                let lanes = l["assets"].as_array().or_else(|| l["automation"].as_array()).cloned().unwrap_or_default();
                assert_eq!(lanes.len(), 1, "one lane (written, then overwritten in place): {l}");
                let id = lanes[0]["asset"].clone();
                let g = crate::mcp::testkit::structured(&mut app1, "automation.get", json!({"asset": id}));
                let dip = g["nodes"][1]["v"].as_f64().unwrap_or(-1.0);
                assert!((dip - 0.3).abs() < 1e-6, "overwritten with the dip (f32 on disk): {g}");
            }
            "export-stems" => {
                let mut files: Vec<String> = std::fs::read_dir(&out)
                    .unwrap()
                    .filter_map(|e| e.ok().map(|e| e.file_name().to_string_lossy().into_owned()))
                    .collect();
                files.sort();
                assert!(files.contains(&"track-1.wav".to_string()) && files.contains(&"track-3.wav".to_string()), "stems on disk: {files:?}");
            }
            other => panic!("example `{other}` has no final-state check — add one to v426"),
        }
    }
}

// ── v427 (card t_ecd09e87): docs/SCRIPTING.md is executable ─────────────
//
// Every ```slscript block in the human guide is parsed and planned (the
// `--dry-run` path). The quick start and the batch-mute recipe also run
// through the real dispatcher on a headless app. A doc snippet that stops
// matching the runner reds this pin instead of shipping as prose.

/// Every fenced block of docs/SCRIPTING.md as `(line, kind, body)`, in
/// document order. `kind` is the fence info string (`slscript`, `sh`, `json`).
fn scripting_doc_blocks() -> Vec<(usize, String, String)> {
    let md = include_str!("../../../docs/SCRIPTING.md");
    let mut out: Vec<(usize, String, String)> = Vec::new();
    let mut cur: Option<(usize, String, String)> = None;
    for (i, line) in md.lines().enumerate() {
        match cur.take() {
            None => {
                let t = line.trim_end();
                if let Some(kind) = t.strip_prefix("```") {
                    if !kind.is_empty() {
                        cur = Some((i + 1, kind.to_string(), String::new()));
                    }
                }
            }
            Some((start, kind, mut body)) => {
                if line.trim_end() == "```" {
                    out.push((start, kind, body));
                } else {
                    body.push_str(line);
                    body.push('\n');
                    cur = Some((start, kind, body));
                }
            }
        }
    }
    out
}


#[test]
fn v427_scripting_doc_every_slscript_block_parses_and_plans() {
    let blocks = scripting_doc_blocks();
    let slscript: Vec<_> = blocks.iter().filter(|(_, k, _)| k == "slscript").collect();
    assert_eq!(slscript.len(), 4, "quick start + batch-mute + render-stems + section-tempos are the slscript blocks");
    let tools = crate::mcp::tools::table();
    for (line, _, text) in &slscript {
        let script = parse(text).unwrap_or_else(|e| panic!("doc block at line {line} must parse: {e:?}"));
        plan(&script, &tools, &no_vars(), Mode::Destructive)
            .unwrap_or_else(|e| panic!("doc block at line {line} must plan: {e:?}"));
    }
}

/// Every `sh` block in the guide: each `slooper --run-script` line must parse
/// through the REAL CLI grammar (`script_cli::parse_args`), so a documented
/// flag that does not exist reds this pin. Comment-only and `echo` lines are
/// shell glue and are skipped; every other line is accepted or refused on
/// its own merits.
#[test]
fn v427_scripting_doc_every_sh_block_flags_parse_through_cli() {
    use crate::mcp::script_cli::parse_args;
    let mut checked = 0usize;
    for (line, kind, text) in scripting_doc_blocks() {
        if kind != "sh" {
            continue;
        }
        for raw in text.lines() {
            let cmd = raw.split('#').next().unwrap_or("").trim();
            if !cmd.starts_with("slooper --run-script") {
                continue;
            }
            // Skip the synopsis: placeholders (`<file|->`), optional groups
            // (`[...]`) and the `...` marker are grammar, not invocations.
            if cmd.contains('<') || cmd.contains('[') || cmd.contains("...") {
                continue;
            }
            let argv: Vec<String> = cmd.split_whitespace().skip(1).map(str::to_string).collect();
            parse_args(&argv).unwrap_or_else(|e| panic!("doc sh block at line {line}: `{cmd}` must parse: {e}"));
            checked += 1;
        }
    }
    assert_eq!(checked, 2, "the two real --run-script invocations in the quick start are parsed (the synopsis is skipped)");
}

/// The `json` block of the guide is the real `done` record: parse it and
/// compare its shape with what `Report::render` emits for a 3-step run.
#[test]
fn v427_scripting_doc_done_record_matches_the_runner_shape() {
    let doc = include_str!("../../../docs/SCRIPTING.md");
    let mut found = None;
    let mut in_block = false;
    for line in doc.lines() {
        if line.trim_end() == "```json" {
            in_block = true;
            continue;
        }
        if in_block && line.trim_end() == "```" {
            break;
        }
        if in_block && found.is_none() {
            found = Some(line.to_string());
        }
    }
    let rec: serde_json::Value = serde_json::from_str(&found.expect("the guide has a json done example"))
        .expect("the done example is valid JSON");
    assert_eq!(rec["done"], json!(true));
    assert_eq!(rec["exit"], json!(0));
    assert!(rec["steps"].is_u64(), "steps is a count: {rec}");
    // The runner emits exactly these keys on the done line.
    let keys: std::collections::BTreeSet<&str> = rec.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(keys, ["done", "exit", "steps"].into_iter().collect());
}

#[test]
fn v427_scripting_doc_quick_start_and_batch_mute_run_through_dispatcher() {
    let blocks = scripting_doc_blocks();
    let mut app = headless_app("v427doc");
    let (qs_line, _, qs) = &blocks[0];
    let r = go(&mut app, qs, &no_vars(), Mode::Write);
    assert_eq!(r.exit, ExitCode::Ok, "quick start (doc line {qs_line}) must run: {:?}", r.error);
    let (mute_line, _, mute) = blocks
        .iter()
        .find(|(_, _, t)| t.contains("\"name\":\"batch-mute\""))
        .expect("batch-mute recipe is in the doc");
    let r = go(&mut app, mute, &no_vars(), Mode::Write);
    assert_eq!(r.exit, ExitCode::Ok, "batch-mute recipe (doc line {mute_line}) must run: {:?}", r.error);
    for t in 2..=5 {
        let g = crate::mcp::testkit::structured(&mut app, "mixer.get", json!({ "track": t }));
        assert_eq!(g["mute"], json!(true), "track {t} muted by the recipe");
    }
}

/// v436 (card t_a8287948): the section-tempos recipe runs through the real
/// dispatcher on a headless app and lands in the App's own tempo map.
#[test]
fn v436_scripting_doc_section_tempos_recipe_runs_through_dispatcher() {
    let blocks = scripting_doc_blocks();
    let (line, _, text) = blocks
        .iter()
        .find(|(_, _, t)| t.contains("\"name\":\"section-tempos\""))
        .expect("section-tempos recipe is in the doc");
    let mut app = headless_app("v436doc");
    app.sample_rate = 48_000;
    let r = go(&mut app, text, &no_vars(), Mode::Write);
    assert_eq!(r.exit, ExitCode::Ok, "section-tempos recipe (doc line {line}) must run: {:?}", r.error);
    let l = crate::mcp::testkit::structured(&mut app, "tempo.sections.list", json!({}));
    assert_eq!(l["count"], json!(3), "{l}");
    assert_eq!(l["sections"][1]["beats"], json!(3));
    assert_eq!(l["sections"][2]["bpm"], json!(140));
}

/// t_9ccb5ab4: the agent section of docs/SCRIPTING.md and the AGENT-GUIDE
/// docs map point to ONE skeleton file; the skeleton is the one the guide
/// embeds, and it plans offline through the real planner.
#[test]
fn v427_scripting_agent_section_pins_the_skeleton_file() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let skel = std::fs::read_to_string(root.join("docs/scripting/skeleton.slscript"))
        .expect("docs/scripting/skeleton.slscript exists");
    let guide = std::fs::read_to_string(root.join("docs/SCRIPTING.md")).expect("docs/SCRIPTING.md");
    let agent = std::fs::read_to_string(root.join("docs/AGENT-GUIDE.md")).expect("docs/AGENT-GUIDE.md");
    let readme = std::fs::read_to_string(root.join("README.md")).expect("README.md");
    assert!(readme.contains("docs/SCRIPTING.md"), "README docs list must link SCRIPTING.md");
    assert!(guide.contains("docs/scripting/skeleton.slscript"), "agent section must name the skeleton file");
    assert!(agent.contains("SCRIPTING.md"), "AGENT-GUIDE docs map must list SCRIPTING.md");
    assert!(agent.contains("## Writing slooper scripts (for agents)"), "AGENT-GUIDE lost its agent scripting section");
    assert!(agent.contains("docs/scripting/skeleton.slscript"), "AGENT-GUIDE section must name the same skeleton file");
    assert!(agent.contains("mcp_tool_dump") && agent.contains("--dry-run"), "AGENT-GUIDE section must cover discovery + dry-run");
    for line in skel.lines().filter(|l| l.starts_with('{')) {
        assert!(guide.contains(line), "SCRIPTING.md lost skeleton line: {line}");
    }
    let script = parse(&skel).expect("skeleton parses");
    let tools = crate::mcp::tools::table();
    let plan = plan(&script, &tools, &BTreeMap::new(), Mode::Write).expect("skeleton validates offline");
    assert_eq!(plan.steps.len(), 2, "plan lists calls only: mixer.set + mixer.get");
}

// ── v3120 (card t_8c2a8a82): `for` over a live result list ──────────────

const EACH_TRACK: &str = r##"{"slscript":1,"mode":"write","name":"each-track"}
{"call":"mixer.list","as":"m"}
{"for":"t","in":"$m.tracks","max":64}
{"call":"mixer.set","args":{"track":"$t.track","control":"vol","value":"$t.track"},"as":"s","expect":[{"path":"row.track","eq":"$t.track"}]}
{"assert":[{"ref":"$s.row.vol","eq":"$t.track"}]}
{"end":true}
{"call":"mixer.get","args":{"track":0}}
"##;

/// Answers every call with the same `structuredContent`; records the tools.
struct Fixed(Value, Vec<String>);

impl Transport for Fixed {
    fn send(&mut self, req: &Value) -> Result<Value, TransportError> {
        self.1.push(format!("{} {}", req["params"]["name"].as_str().unwrap_or("?"), req["params"]["arguments"]));
        Ok(json!({"jsonrpc":"2.0","id":req["id"],"result":{"content":[],"structuredContent":self.0}}))
    }
}

fn run_fixed(text: &str, reply: Value, max: Mode) -> (Report, Vec<String>) {
    let mut t = Fixed(reply, Vec::new());
    let r = run(&parse(text).unwrap(), &crate::mcp::tools::table(), &no_vars(), max, &mut t);
    (r, t.1)
}

#[test]
fn v3120_script_each_applies_a_write_to_every_track_of_a_live_result() {
    let mut app = five_app("v3120each");
    let n = app.n_tracks;
    assert!(n >= 2, "the loop needs several tracks to prove anything");
    let r = go(&mut app, EACH_TRACK, &no_vars(), Mode::Write);
    assert_eq!(r.exit, ExitCode::Ok, "{:?}", r.error);
    // Final state: each strip got ITS OWN row's value.
    let l = crate::mcp::testkit::structured(&mut app, "mixer.list", json!({}));
    let vols: Vec<u64> = l["tracks"].as_array().unwrap().iter().map(|t| t["vol"].as_u64().unwrap()).collect();
    assert_eq!(vols, (0..n as u64).collect::<Vec<_>>());
    // Call order = list order, body records keep their source line.
    let mut want = vec![(2, "mixer.list".to_string())];
    want.extend((0..n).map(|_| (4, "mixer.set".to_string())));
    want.push((7, "mixer.get".to_string()));
    assert_eq!(r.calls(), want);
    assert_eq!(r.steps, 2 + 2 * n, "the loop itself is not a step");
    // Same script + same project = same bytes.
    let again = go(&mut five_app("v3120each2"), EACH_TRACK, &no_vars(), Mode::Write);
    assert_eq!(r.render(LogMode::Full), again.render(LogMode::Full));
}

#[test]
fn v3120_script_each_dry_run_is_offline_exact_and_bounded() {
    let mut nobody = Fixed(json!({}), Vec::new());
    let args: Vec<String> = ["--run-script", "x.slscript", "--dry-run"].map(String::from).to_vec();
    let cli = crate::mcp::script_cli::parse_args(&args).unwrap();
    let tools = crate::mcp::tools::table();
    let out = crate::mcp::script_cli::execute(&cli, EACH_TRACK, &tools, &mut nobody);
    assert_eq!((out.exit, out.stderr.as_str()), (0, ""));
    assert!(nobody.1.is_empty(), "a dry run sends nothing: {:?}", nobody.1);
    let rows: Vec<Value> = out.stdout.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(rows.len(), 1 + 3 + 1, "a live list is planned once, not guessed: {}", out.stdout);
    assert_eq!(
        rows[2],
        json!({
            "seq": 2, "line": 4, "call": "mixer.set", "mode": "write", "idempotent": rows[2]["idempotent"],
            "args": {"track": "<$t.track>", "control": "vol", "value": "<$t.track>"},
            "each": [{"for": "t", "in": "<$m.tracks>", "max": 64}],
        })
    );
    assert!(rows[1].get("each").is_none() && rows[3].get("each").is_none(), "only the body is marked");
    assert_eq!(rows[4]["calls"], json!(3));
    assert_eq!(rows[4]["max_calls"], json!(66), "1 + 64 + 1");
    assert_eq!(rows[4]["mode_required"], json!("write"));
    let again = crate::mcp::script_cli::execute(&cli, EACH_TRACK, &tools, &mut nobody);
    assert_eq!(out, again);

    // A list the script already holds (header var, `--var`) is planned exactly.
    let text = r##"{"slscript":1,"mode":"read","vars":{"list":[3,1]}}
{"for":"t","in":"$list","max":3}
{"call":"mixer.get","args":{"track":"$t"}}
{"end":true}
"##;
    let tracks = |vars: &BTreeMap<String, Value>| -> Vec<Value> {
        let p = plan(&parse(text).unwrap(), &tools, vars, Mode::Read).unwrap();
        assert!(!p.render().contains("max_calls"), "nothing open-ended to report");
        p.steps.iter().map(|s| s.args["track"].clone()).collect()
    };
    assert_eq!(tracks(&no_vars()), [json!(3), json!(1)]);
    assert_eq!(tracks(&BTreeMap::from([("list".into(), json!([5]))])), [json!(5)]);
    let long = BTreeMap::from([("list".to_string(), json!([0, 1, 2, 3]))]);
    let e = plan(&parse(text).unwrap(), &tools, &long, Mode::Read).unwrap_err();
    assert_eq!((e.exit, e.line), (ExitCode::Invalid, 2), "too long and known: refused before the run");
}

#[test]
fn v3120_script_each_limits_hold_before_and_during_the_run() {
    let hdr = "{\"slscript\":1,\"mode\":\"write\"}\n{\"call\":\"mixer.list\",\"as\":\"m\"}\n";
    let body = "{\"call\":\"mixer.set\",\"args\":{\"track\":\"$t.track\",\"control\":\"vol\",\"value\":1}}\n";
    let end = "{\"end\":true}\n";
    let each = |v: &str, max: usize| format!("{{\"for\":\"{v}\",\"in\":\"$m.tracks\",\"max\":{max}}}\n");
    for (head, frag) in [
        (r#"{"for":"t","in":"$m.tracks"}"#.to_string(), "needs \"max\""),
        (r#"{"for":"t","in":"$m.tracks","max":0}"#.to_string(), "1..=4096"),
        (r#"{"for":"t","in":"$m.tracks","max":4097}"#.to_string(), "1..=4096"),
        (r#"{"for":"t","in":"$m.tracks","max":"$n"}"#.to_string(), "1..=4096"),
        (r#"{"for":"t","in":"x$m.tracks","max":4}"#.to_string(), "exactly one `$name.path` reference"),
        (r#"{"for":"t","in":"tracks","max":4}"#.to_string(), "exactly one `$name.path` reference"),
        // v1 literal loops keep their grammar.
        (r#"{"for":"t","in":[1],"max":4}"#.to_string(), "unknown key `max`"),
    ] {
        let e = parse(&format!("{hdr}{head}\n{body}{end}")).expect_err(&head);
        assert_eq!((e.exit, e.line), (ExitCode::Invalid, 3), "{head}");
        assert!(e.message.contains(frag), "{head}: {}", e.message);
    }
    // The 10 000-step cap charges `max` iterations, alone and nested, in
    // both nestings with a literal loop. 1 call + max x (bind + 1 step).
    assert!(parse(&format!("{hdr}{}{body}{end}", each("t", 4096))).is_ok());
    for (name, text) in [
        ("two in a row", format!("{hdr}{}{body}{end}{}{body}{end}", each("t", 4096), each("t", 4096))),
        ("nested", format!("{hdr}{}{}{body}{end}{end}", each("a", 100), each("t", 100))),
        ("in a literal loop", format!("{hdr}{{\"for\":\"i\",\"range\":[0,100]}}\n{}{body}{end}{end}", each("t", 100))),
        ("around one", format!("{hdr}{}{{\"for\":\"i\",\"range\":[0,100]}}\n{body}{end}{end}", each("t", 100))),
    ] {
        let e = parse(&text).expect_err(name);
        assert!(e.exit == ExitCode::Invalid && e.message.contains("exceeds 10000 steps"), "{name}: {}", e.message);
    }
    // A live list longer than `max`: stop at the loop, no partial pass.
    let mut app = five_app("v3120long");
    let n = app.n_tracks;
    let before = crate::mcp::testkit::structured(&mut app, "mixer.list", json!({}));
    let r = go(&mut app, &format!("{hdr}{}{body}{end}", each("t", n - 1)), &no_vars(), Mode::Write);
    let e = r.error.clone().unwrap();
    assert_eq!((r.exit, e.line), (ExitCode::Expect, 3), "{}", e.message);
    assert!(e.message.contains(&format!("has {n} items, more than its max={}", n - 1)), "{}", e.message);
    assert_eq!(r.calls().len(), 1, "no iteration ran");
    assert_eq!(before, crate::mcp::testkit::structured(&mut app, "mixer.list", json!({})));
    // `max` itself is allowed; an empty list runs nothing; a non-list fails.
    let r = go(&mut app, &format!("{hdr}{}{body}{end}", each("t", n)), &no_vars(), Mode::Write);
    assert_eq!((r.exit, r.calls().len()), (ExitCode::Ok, 1 + n));
    let text = format!("{hdr}{}{body}{end}", each("t", 4));
    let (r, sent) = run_fixed(&text, json!({"tracks": []}), Mode::Write);
    assert_eq!((r.exit, sent.len()), (ExitCode::Ok, 1));
    for (reply, frag) in [(json!({"tracks": {"a": 1}}), "needs a list, got an object"), (json!({}), "path absent")] {
        let (r, sent) = run_fixed(&text, reply, Mode::Write);
        assert_eq!((r.exit, sent.len()), (ExitCode::Expect, 1));
        assert!(r.error.unwrap().message.contains(frag), "{frag}");
    }
}

#[test]
fn v3120_script_each_keeps_every_permission_layer() {
    let tracks = json!({"tracks": [{"track": 0}, {"track": 1}]});
    let script = |mode: &str, tool: &str| {
        format!(
            "{{\"slscript\":1,\"mode\":\"{mode}\"}}\n{{\"call\":\"mixer.list\",\"as\":\"m\"}}\n\
             {{\"for\":\"t\",\"in\":\"$m.tracks\",\"max\":8}}\n{tool}\n{{\"end\":true}}\n"
        )
    };
    let set = r#"{"call":"mixer.set","args":{"track":"$t.track","control":"vol","value":1}}"#;
    let del = r#"{"call":"clips.delete","args":{"track":"$t.track","lane":0,"index":0}}"#;
    // Declared mode and the caller's cap: refused before the first call.
    for (text, max, frag) in [
        (script("read", set), Mode::Write, "declares mode \"read\""),
        (script("write", del), Mode::Destructive, "declares mode \"write\""),
        (script("destructive", del), Mode::Write, "invoker cap"),
        (script("write", r#"{"call":"nope.tool"}"#), Mode::Write, "unknown tool"),
        (script("write", r#"{"call":"mixer.set","args":{"track":"$x"}}"#), Mode::Write, "unknown variable `$x`"),
    ] {
        let (r, sent) = run_fixed(&text, tracks.clone(), max);
        let e = r.error.unwrap();
        assert_eq!((r.exit, e.line, sent.len()), (ExitCode::Invalid, 4, 0), "{frag}: {}", e.message);
        assert!(e.message.contains(frag), "{}", e.message);
    }
    // The MCP settings stay out of reach when the NAME comes from the list.
    let (r, sent) = run_fixed(
        &script("write", r#"{"call":"settings.set","args":{"name":"$t","value":false}}"#),
        json!({"tracks": ["mcp_read_only"]}),
        Mode::Write,
    );
    assert_eq!((r.exit, sent.len()), (ExitCode::Invalid, 1), "only the list call went out: {sent:?}");
    // The app's read-only latch stops the first iteration.
    let mut app = five_app("v3120latch");
    app.mcp_read_only = true;
    let r = go(&mut app, EACH_TRACK, &no_vars(), Mode::Write);
    assert_eq!((r.exit, r.calls().len()), (ExitCode::Latched, 2));
}

#[test]
fn v3120_script_each_scoping_nesting_and_plain_data_items() {
    // Nested over a field of the outer item; the list is fixed on entry even
    // though the body reuses its capture name.
    let text = r##"{"slscript":1,"mode":"read","vars":{"last":"none"}}
{"call":"mixer.list","as":"m"}
{"for":"row","in":"$m.rows","max":4}
{"for":"n","in":"$row.names","max":4}
{"call":"core.echo","args":{"text":"$n"},"as":"m"}
{"set":"last","value":"$n"}
{"end":true}
{"end":true}
{"call":"core.echo","args":{"text":"last ${last}"}}
"##;
    let reply = json!({"rows": [{"names": ["a", "$last"]}, {"names": []}, {"names": ["b"]}]});
    let (r, sent) = run_fixed(text, reply, Mode::Read);
    assert_eq!(r.exit, ExitCode::Ok, "{:?}", r.error);
    // `$last` came from the project: it is text, never a reference.
    let echo = |s: &str| format!("core.echo {}", json!({"text": s}));
    assert_eq!(sent[1..], [echo("a"), echo("$last"), echo("b"), echo("last b")]);
    let p = plan(&parse(text).unwrap(), &crate::mcp::tools::table(), &no_vars(), Mode::Read).unwrap().render();
    assert!(p.contains(r#""each":[{"for":"row","in":"<$m.rows>","max":4},{"for":"n","in":"<$row.names>","max":4}]"#), "{p}");
    assert!(p.contains("last <$last>"), "the loop may have changed it, so the plan does not claim \"none\": {p}");
    assert!(p.contains("\"max_calls\":18"), "1 + 4 x 4 + 1: {p}");
    // The list can be empty, so a name born in the body is unknown after it,
    // and unknown in the body before its own assignment.
    for (tail, line) in [
        ("{\"call\":\"core.echo\",\"args\":{\"text\":\"x\"},\"as\":\"g\"}\n{\"end\":true}\n{\"set\":\"y\",\"value\":\"$g.echo\"}\n", 6),
        ("{\"set\":\"y\",\"value\":\"$g.echo\"}\n{\"call\":\"core.echo\",\"args\":{\"text\":\"x\"},\"as\":\"g\"}\n{\"end\":true}\n", 4),
        ("{\"end\":true}\n{\"set\":\"y\",\"value\":\"$t\"}\n", 5),
    ] {
        let text = format!(
            "{{\"slscript\":1,\"mode\":\"read\"}}\n{{\"call\":\"mixer.list\",\"as\":\"m\"}}\n{{\"for\":\"t\",\"in\":\"$m.rows\",\"max\":2}}\n{tail}"
        );
        let (r, sent) = run_fixed(&text, json!({"rows": [1]}), Mode::Read);
        let e = r.error.unwrap();
        assert_eq!((r.exit, e.line, sent.len()), (ExitCode::Invalid, line, 0), "{tail}: {}", e.message);
    }
}

#[test]
fn v3120_script_v1_plan_and_log_bytes_are_unchanged() {
    // Captured from the v417 runner: literal loops stay fully expanded and
    // gain no new key in either output.
    let text = r##"{"slscript":1,"mode":"read","name":"v1","vars":{"a":1}}
{"for":"i","in":["$a",0]}
{"call":"core.echo","args":{"text":"t${i}"},"as":"e"}
{"end":true}
{"set":"z","value":"$e.echo"}
"##;
    let p = plan(&parse(text).unwrap(), &crate::mcp::tools::table(), &no_vars(), Mode::Read).unwrap();
    assert_eq!(p.render(), V1_PLAN);
    let r = go(&mut headless_app("v3120v1"), text, &no_vars(), Mode::Read);
    assert_eq!(r.render(LogMode::Full), V1_LOG);
}

const V1_PLAN: &str = r#"{"name":"v1","plan":true,"slscript":1,"vars":{"a":1}}
{"args":{"text":"t1"},"call":"core.echo","idempotent":true,"line":3,"mode":"read","seq":1}
{"args":{"text":"t0"},"call":"core.echo","idempotent":true,"line":3,"mode":"read","seq":2}
{"calls":2,"exit":0,"mode_required":"read","plan_done":true}
"#;
const V1_LOG: &str = r#"{"name":"v1","slscript":1,"vars":{"a":1}}
{"args":{"text":"t1"},"call":"core.echo","line":3,"ok":true,"result":{"echo":"t1","server":"slooper 0.26.0"},"seq":1}
{"args":{"text":"t0"},"call":"core.echo","line":3,"ok":true,"result":{"echo":"t0","server":"slooper 0.26.0"},"seq":2}
{"line":5,"seq":3,"set":"z","value":"t0"}
{"done":true,"exit":0,"steps":3}
"#;
