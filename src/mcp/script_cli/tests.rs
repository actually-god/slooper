//! v410 pins — the `--run-script` CLI shim (card t_68f91f62).
//! Quick tier: the pure pieces (argument grammar, retry classifier,
//! execute() over a fake transport). Slow tier: the REAL app binary as a
//! child against a headless app's live endpoint, asserting exit codes
//! 0/1/2/3/4 on the wire (+ `--out`/`.exit`).

use std::collections::VecDeque;

use serde_json::{json, Value};

use super::*;
use crate::mcp::testkit::{clear_data_dir, isolated_data_dir};
use crate::ui::headless_app;

fn args(s: &str) -> Vec<String> {
    s.split_whitespace().map(String::from).collect()
}

#[test]
fn v410_cli_args_grammar() {
    let c = parse_args(&args("--run-script a.slscript --var n=3 --var s=/tmp/x --var b=true --max-mode destructive --log calls --out o.log --endpoint e.json --dry-run --live")).unwrap();
    assert_eq!(c.file, "a.slscript");
    assert_eq!(c.vars["n"], json!(3), "JSON-typed value stays a number");
    assert_eq!(c.vars["s"], json!("/tmp/x"), "non-JSON value is a plain string");
    assert_eq!(c.vars["b"], json!(true));
    assert_eq!(c.max_mode, Mode::Destructive);
    assert_eq!(c.log, LogMode::Calls);
    assert!(c.dry_run && c.live);
    assert_eq!(c.out.unwrap().to_str(), Some("o.log"));
    // defaults: write cap, full log, stdin dash
    let d = parse_args(&args("--run-script -")).unwrap();
    assert_eq!((d.file.as_str(), d.max_mode, d.log), ("-", Mode::Write, LogMode::Full));
    // usage errors (exit 2 in main_entry)
    for bad in [
        "", "--run-script", "--run-script x --var nope", "--run-script x --var 1a=2",
        "--run-script x --max-mode root", "--run-script x --log loud", "--run-script x --live",
        "--run-script x --frobnicate",
    ] {
        assert!(parse_args(&args(bad)).is_err(), "`{bad}` must be a usage error");
    }
}

#[test]
fn v410_cli_retry_classifier_never_retries_32002() {
    let code = |c: i64| json!({"jsonrpc": "2.0", "id": 1, "error": {"code": c, "message": "x"}});
    assert!(retry_decision(&code(-32001)), "queue full = not executed = retry");
    for c in [-32002, -32000, -32003, -32601, -32602] {
        assert!(!retry_decision(&code(c)), "{c} must NEVER be retried (-32002 = still queued)");
    }
    assert!(!retry_decision(&json!({"result": {}})));

    // -32002 through the loop: exactly one attempt, no pause.
    let (mut tries, mut pauses) = (0, 0);
    let r = send_with_retry(
        &mut || {
            tries += 1;
            Ok(code(-32002))
        },
        &mut || pauses += 1,
    )
    .unwrap();
    assert_eq!((tries, pauses), (1, 0), "-32002 sent exactly once");
    assert_eq!(r["error"]["code"], -32002);

    // -32001 forever: 1 + 5 attempts, 5 pauses, last reply surfaced.
    let (mut tries, mut pauses) = (0, 0);
    let r = send_with_retry(&mut || { tries += 1; Ok(code(-32001)) }, &mut || pauses += 1).unwrap();
    assert_eq!((tries, pauses), (6, 5));
    assert_eq!(r["error"]["code"], -32001);

    // -32001 twice, then success: stops as soon as it lands.
    let mut q: VecDeque<Value> = VecDeque::from([code(-32001), code(-32001), json!({"result": {"ok": 1}})]);
    let mut tries = 0;
    let r = send_with_retry(&mut || { tries += 1; Ok(q.pop_front().unwrap()) }, &mut || {}).unwrap();
    assert_eq!((tries, r["result"]["ok"].clone()), (3, json!(1)));
}

/// Replays canned replies; records requests.
struct Fake {
    replies: VecDeque<Result<Value, TransportError>>,
    seen: Vec<Value>,
}
impl Transport for Fake {
    fn send(&mut self, req: &Value) -> Result<Value, TransportError> {
        self.seen.push(req.clone());
        self.replies.pop_front().expect("unexpected extra request")
    }
}
fn fake(r: Vec<Result<Value, TransportError>>) -> Fake {
    Fake { replies: r.into(), seen: vec![] }
}
fn echo_ok() -> Value {
    json!({"jsonrpc": "2.0", "id": 1, "result": {"isError": false, "content": [{"type": "text", "text": "{}"}], "structuredContent": {"echo": "hi"}}})
}
const READ_ECHO: &str = "{\"slscript\":1,\"mode\":\"read\",\"name\":\"t\"}\n{\"call\":\"core.echo\",\"args\":{\"text\":\"hi\"}}\n";

#[test]
fn v410_cli_execute_exit_codes_over_a_fake_transport() {
    let tools = tools::table();
    let cli = parse_args(&args("--run-script -")).unwrap();

    // 0: success; the log's last line is the done record.
    let o = execute(&cli, READ_ECHO, &tools, &mut fake(vec![Ok(echo_ok())]));
    assert_eq!(o.exit, 0);
    assert!(o.stdout.trim_end().ends_with("{\"done\":true,\"exit\":0,\"steps\":1}"), "{}", o.stdout);

    // 1: isError result; stderr names the line.
    let err = json!({"jsonrpc":"2.0","id":1,"result":{"isError":true,"content":[{"type":"text","text":"nope"}],"structuredContent":{"error":"out_of_range"}}});
    let o = execute(&cli, READ_ECHO, &tools, &mut fake(vec![Ok(err)]));
    assert_eq!(o.exit, 1);
    assert!(o.stderr.starts_with("error: <stdin>:2: "), "{}", o.stderr);
    assert!(o.stdout.contains("\"error\":{\"exit\":1,\"line\":2"), "error record before done: {}", o.stdout);

    // 2: invalid script — nothing was sent.
    let mut f = fake(vec![]);
    let o = execute(&cli, "{\"slscript\":1,\"mode\":\"read\",\"name\":\"t\"}\n{\"call\":\"no.such\",\"args\":{}}\n", &tools, &mut f);
    assert_eq!(o.exit, 2);
    assert!(f.seen.is_empty(), "validation runs before the first request");
    // ...and an unparsable script too.
    assert_eq!(execute(&cli, "not json", &tools, &mut fake(vec![])).exit, 2);

    // 3: no instance.
    let o = execute(&cli, READ_ECHO, &tools, &mut fake(vec![Err(TransportError::NoInstance("gone".into()))]));
    assert_eq!(o.exit, 3);

    // 4: latch.
    let latch = json!({"jsonrpc":"2.0","id":1,"error":{"code":-32003,"message":"read-only latch"}});
    assert_eq!(execute(&cli, READ_ECHO, &tools, &mut fake(vec![Ok(latch)])).exit, 4);

    // 5: -32002 = ONE request only, exit 5.
    let t2 = json!({"jsonrpc":"2.0","id":1,"error":{"code":-32002,"message":"UI-thread timeout"}});
    let mut f = fake(vec![Ok(t2)]);
    assert_eq!(execute(&cli, READ_ECHO, &tools, &mut f).exit, 5);
    assert_eq!(f.seen.len(), 1);

    // 6: expect failed.
    let exp = "{\"slscript\":1,\"mode\":\"read\",\"name\":\"t\"}\n{\"call\":\"core.echo\",\"args\":{\"text\":\"hi\"},\"expect\":[{\"path\":\"echo\",\"eq\":\"other\"}]}\n";
    assert_eq!(execute(&cli, exp, &tools, &mut fake(vec![Ok(echo_ok())])).exit, 6);

    // --log none: only the done line on stdout.
    let cn = parse_args(&args("--run-script - --log none")).unwrap();
    let o = execute(&cn, READ_ECHO, &tools, &mut fake(vec![Ok(echo_ok())]));
    assert_eq!(o.stdout, "{\"done\":true,\"exit\":0,\"steps\":1}\n");
}

#[test]
fn v410_cli_max_mode_cap_and_dry_run_offline() {
    let tools = tools::table();
    let w = "{\"slscript\":1,\"mode\":\"write\",\"name\":\"w\"}\n{\"call\":\"mixer.set\",\"args\":{\"track\":0,\"control\":\"vol\",\"value\":90}}\n";
    let cap = parse_args(&args("--run-script - --max-mode read")).unwrap();
    let mut f = fake(vec![]);
    assert_eq!(execute(&cap, w, &tools, &mut f).exit, 2, "invoker cap exceeded = usage error");
    assert!(f.seen.is_empty());
    // --dry-run needs no instance and sends nothing.
    let dry = parse_args(&args("--run-script - --dry-run")).unwrap();
    let o = execute(&dry, w, &tools, &mut f);
    assert_eq!(o.exit, 0);
    assert!(o.stdout.contains("\"plan_done\":true") && f.seen.is_empty());
}

#[test]
fn v410_cli_dry_run_live_reads_latch_and_skew() {
    let tools = tools::table();
    let w = "{\"slscript\":1,\"mode\":\"write\",\"name\":\"w\"}\n{\"call\":\"mixer.set\",\"args\":{\"track\":0,\"control\":\"vol\",\"value\":90}}\n";
    let live = parse_args(&args("--run-script - --dry-run --live")).unwrap();
    let list = json!({"jsonrpc":"2.0","id":1,"result":{"tools": tools.iter().map(|t| t.render()).collect::<Vec<_>>()}});
    let get = |latched: bool| json!({"jsonrpc":"2.0","id":2,"result":{"isError":false,"structuredContent":{"value":latched}}});
    // clean instance -> 0
    assert_eq!(execute(&live, w, &tools, &mut fake(vec![Ok(list.clone()), Ok(get(false))])).exit, 0);
    // latch on + write plan -> exit 4 (would be refused)
    assert_eq!(execute(&live, w, &tools, &mut fake(vec![Ok(list.clone()), Ok(get(true))])).exit, 4);
    // instance missing the tool -> version skew = 2
    let empty = json!({"jsonrpc":"2.0","id":1,"result":{"tools":[]}});
    assert_eq!(execute(&live, w, &tools, &mut fake(vec![Ok(empty)])).exit, 2);
    // no instance -> 3
    assert_eq!(execute(&live, w, &tools, &mut fake(vec![Err(TransportError::NoInstance("x".into()))])).exit, 3);
}

#[test]
fn v410_cli_out_file_and_exit_sidecar() {
    let dir = std::env::temp_dir().join("slooper-v410-out");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("run.log");
    write_out(&p, "{\"done\":true}\n", 4).unwrap();
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "{\"done\":true}\n");
    assert_eq!(std::fs::read_to_string(dir.join("run.log.exit")).unwrap(), "4\n");
    let _ = std::fs::remove_dir_all(&dir);
}

// ── slow tier: the real app binary as the child ─────────────────────────

/// SLOOPER_PROBE_EXE (CI-staged, W12e rule) -> CARGO_BIN_EXE_slooper ->
/// sibling-of-deps derive. Never the build.rs-baked path / the harness.
fn app_binary() -> std::path::PathBuf {
    for var in ["SLOOPER_PROBE_EXE", "CARGO_BIN_EXE_slooper"] {
        if let Some(p) = std::env::var_os(var).filter(|p| !p.is_empty()) {
            return p.into();
        }
    }
    let exe = std::env::current_exe().expect("test exe path");
    let dir = exe.parent().and_then(|p| p.parent()).expect("deps parent");
    let p = dir.join(if cfg!(windows) { "slooper.exe" } else { "slooper" });
    assert!(p.exists(), "no staged app exe (SLOOPER_PROBE_EXE / CARGO_BIN_EXE_slooper) and no sibling bin at {}", p.display());
    p
}

/// Run `slooper --run-script <script file> <extra…>` as a child while this
/// thread plays the frame loop (draining the MCP queue). Bounded: a child
/// that never exits is KILLED and FAILS the pin. Returns (exit, stdout).
fn run_child(app: &mut crate::ui::App, dir: &std::path::Path, script: &str, extra: &[&str]) -> (i32, String) {
    let f = dir.join("t.slscript");
    std::fs::write(&f, script).unwrap();
    let mut child = std::process::Command::new(app_binary())
        .arg("--run-script")
        .arg(&f)
        .args(extra)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("spawn --run-script child");
    let t0 = std::time::Instant::now();
    loop {
        if let Some(mut srv) = app.mcp.take() {
            srv.drain(app);
            app.mcp = Some(srv);
        }
        if child.try_wait().ok().flatten().is_some() {
            break;
        }
        if t0.elapsed() > std::time::Duration::from_secs(30) {
            let _ = child.kill();
            panic!("--run-script child did not exit within 30 s");
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let out = child.wait_with_output().expect("reap child");
    let code = out.status.code().expect("exit code (not a signal)");
    (code, String::from_utf8_lossy(&out.stdout).into_owned())
}

#[test]
#[ignore = "slow-tier: spawns the app binary + real socket"]
fn v410_cli_child_exit_codes_0_1_2_3_4() {
    let dir = isolated_data_dir("v410cli");
    let ctx = egui::Context::default();
    let mut app = headless_app("v410cli");
    app.mcp_port = 0;
    app.mcp_enabled = true;
    app.mcp_frame(&ctx);
    assert!(app.mcp.as_ref().unwrap().is_running(), "server up");

    // 0: a read script round-trips echo through the live instance.
    let (c, out) = run_child(&mut app, &dir, READ_ECHO, &[]);
    assert_eq!(c, 0, "stdout: {out}");
    assert!(out.contains("\"echo\":\"hi\""), "{out}");

    // 0 + --out: log file and `.exit` sidecar agree.
    let outf = dir.join("run.log");
    let (c, _) = run_child(&mut app, &dir, READ_ECHO, &["--out", outf.to_str().unwrap()]);
    assert_eq!(c, 0);
    assert!(std::fs::read_to_string(&outf).unwrap().contains("\"done\":true"));
    assert_eq!(std::fs::read_to_string(dir.join("run.log.exit")).unwrap().trim(), "0");

    // 1: a call the app refuses (track far out of range).
    let bad = "{\"slscript\":1,\"mode\":\"write\",\"name\":\"b\"}\n{\"call\":\"mixer.set\",\"args\":{\"track\":9999,\"control\":\"vol\",\"value\":90}}\n";
    let (c, out) = run_child(&mut app, &dir, bad, &[]);
    assert_eq!(c, 1, "stdout: {out}");

    // 2: validation failure, nothing executed.
    let inv = "{\"slscript\":1,\"mode\":\"read\",\"name\":\"i\"}\n{\"call\":\"no.such.tool\",\"args\":{}}\n";
    let (c, _) = run_child(&mut app, &dir, inv, &[]);
    assert_eq!(c, 2);

    // 4: read-only latch on -> the write is refused.
    app.mcp_read_only = true;
    let w = "{\"slscript\":1,\"mode\":\"write\",\"name\":\"w\"}\n{\"call\":\"mixer.set\",\"args\":{\"track\":0,\"control\":\"vol\",\"value\":90}}\n";
    let (c, out) = run_child(&mut app, &dir, w, &[]);
    assert_eq!(c, 4, "stdout: {out}");
    app.mcp_read_only = false;

    // 3: endpoint file gone -> no usable instance.
    let _ = std::fs::remove_file(crate::mcp::bridge::endpoint_path());
    let (c, _) = run_child(&mut app, &dir, READ_ECHO, &[]);
    assert_eq!(c, 3);

    clear_data_dir();
    let _ = std::fs::remove_dir_all(&dir);
}
