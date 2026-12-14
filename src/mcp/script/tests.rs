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
    // `Transport`; the one in-process impl calls `rpc::dispatch`.
    let src = include_str!("../script.rs");
    let code = src.split("#[cfg(test)]").next().unwrap();
    let live: Vec<&str> = code.lines().filter(|l| !l.trim_start().starts_with("//")).collect();
    let joined = live.join("\n");
    assert_eq!(joined.matches("rpc::dispatch(").count(), 1, "exactly one dispatch call site");
    for banned in ["app.arr", "app.assets", ".execute(", "SystemTime", "Instant::now", "std::env::var", "thread::sleep", "std::fs"] {
        assert!(!joined.contains(banned), "script.rs must not use `{banned}`");
    }
}
