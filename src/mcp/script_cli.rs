//! v410 — the `slooper --run-script` CLI shim (docs/SCRIPTING-DESIGN.md
//! §2/§4/§6/§8; card t_68f91f62, SCRIPT series slice b).
//!
//! `main()` hands the argument vector here BEFORE any GUI/JACK/config
//! init: this process is a pipe client of the live instance's loopback
//! endpoint, never a second DAW. All script semantics (parse, validate,
//! interpret, log) live in [`super::script`]; this file adds only
//!
//! * the argument grammar ([`parse_args`], pure),
//! * the HTTP [`Transport`] over `bridge::read_endpoint_at` / `forward_full`
//!   with the safety-critical retry rules ([`retry_decision`], pure):
//!   `-32001` (queue full = NOT executed) is retried ≤5× at a fixed
//!   200 ms; `-32002` (UI wait expired = the command is STILL QUEUED and
//!   will run) is NEVER retried — retrying a non-idempotent write would
//!   double-apply — and surfaces as exit 5,
//! * output plumbing: stdout log, `--out <file>` + `<file>.exit`,
//!   `--dry-run [--live]`,
//! * the Windows console attach (G13: the exe is GUI-subsystem).

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::time::Duration;

use serde_json::{json, Value};

use super::bridge;
use super::script::{self, ExitCode, LogMode, Mode, Plan, ScriptError, Sleeper, Transport, TransportError};
use super::tools::{self, ToolDef};

/// `-32001` retries after the first attempt, and their fixed pacing gap.
const BUSY_RETRIES: usize = 5;
const BUSY_GAP: Duration = Duration::from_millis(200);

// ── arguments ───────────────────────────────────────────────────────────

/// A parsed `--run-script` invocation.
#[derive(Clone, Debug, PartialEq)]
pub struct Cli {
    /// Script path, or `-` for stdin.
    pub file: String,
    pub dry_run: bool,
    pub live: bool,
    pub vars: BTreeMap<String, Value>,
    pub max_mode: Mode,
    pub log: LogMode,
    pub out: Option<PathBuf>,
    pub endpoint: Option<PathBuf>,
}

impl Cli {
    /// A run of `file` with every option at its default.
    pub(crate) fn new(file: String) -> Cli {
        Cli {
            file,
            dry_run: false,
            live: false,
            vars: BTreeMap::new(),
            max_mode: Mode::Write,
            log: LogMode::Full,
            out: None,
            endpoint: None,
        }
    }
}

/// `--var name=value`: the value is JSON when it parses as JSON (so `2`
/// is a number, `true` a bool, `"a b"` a string) and a plain string
/// otherwise (`/tmp/x`). The name must be a script identifier.
fn parse_var(s: &str) -> Result<(String, Value), String> {
    let Some((k, v)) = s.split_once('=') else {
        return Err(format!("--var wants name=value, got `{s}`"));
    };
    let ident = !k.is_empty()
        && !k.starts_with(|c: char| c.is_ascii_digit())
        && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !ident {
        return Err(format!("--var name `{k}` is not an identifier"));
    }
    let val = serde_json::from_str::<Value>(v).unwrap_or_else(|_| Value::String(v.to_string()));
    Ok((k.to_string(), val))
}

/// Parse everything after the program name. `Err` = usage error (exit 2).
pub(crate) fn parse_args(args: &[String]) -> Result<Cli, String> {
    let mut cli = Cli::new(String::new());
    let mut have_file = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = |flag: &str| -> Result<String, String> {
            it.next().cloned().ok_or_else(|| format!("{flag} needs a value"))
        };
        match a.as_str() {
            "--run-script" => {
                cli.file = value("--run-script")?;
                have_file = true;
            }
            "--dry-run" => cli.dry_run = true,
            "--live" => cli.live = true,
            "--var" => {
                let (k, v) = parse_var(&value("--var")?)?;
                cli.vars.insert(k, v);
            }
            "--max-mode" => {
                let m = value("--max-mode")?;
                cli.max_mode = Mode::parse(&m)
                    .ok_or_else(|| format!("--max-mode `{m}`: expected read|write|destructive"))?;
            }
            "--log" => {
                cli.log = match value("--log")?.as_str() {
                    "full" => LogMode::Full,
                    "calls" => LogMode::Calls,
                    "none" => LogMode::None,
                    o => return Err(format!("--log `{o}`: expected full|calls|none")),
                };
            }
            "--out" => cli.out = Some(PathBuf::from(value("--out")?)),
            "--endpoint" => cli.endpoint = Some(PathBuf::from(value("--endpoint")?)),
            o => return Err(format!("unknown argument `{o}` (see docs/SCRIPTING-DESIGN.md §2)")),
        }
    }
    if !have_file || cli.file.is_empty() {
        return Err("--run-script needs a script file (or `-` for stdin)".into());
    }
    if cli.live && !cli.dry_run {
        return Err("--live only modifies --dry-run".into());
    }
    Ok(cli)
}

// ── HTTP transport + retry rules ────────────────────────────────────────

/// Should a JSON-RPC reply be re-sent? ONLY `-32001` (queue full: the
/// command was never executed). `-32002` means the command is still
/// queued and WILL run later — never retried (design §4); `-32000` and
/// everything else are final too.
pub(crate) fn retry_decision(resp: &Value) -> bool {
    resp.get("error").and_then(|e| e.get("code")).and_then(|c| c.as_i64()) == Some(-32001)
}

/// Send via `attempt`, retrying per [`retry_decision`] (≤ [`BUSY_RETRIES`]
/// retries, `pause` between them). The last reply — retried-out `-32001`
/// included — is returned as-is for the interpreter to classify (exit 5).
pub fn send_with_retry(
    attempt: &mut dyn FnMut() -> Result<Value, TransportError>,
    pause: &mut dyn FnMut(),
) -> Result<Value, TransportError> {
    let mut retries = 0;
    loop {
        let resp = attempt()?;
        if retry_decision(&resp) && retries < BUSY_RETRIES {
            retries += 1;
            pause();
            continue;
        }
        return Ok(resp);
    }
}

/// The live instance over loopback HTTP. The endpoint file is re-read per
/// request so an app restart (new token / port) is picked up mid-script.
struct HttpTransport {
    pub endpoint: Option<PathBuf>,
}

impl HttpTransport {
    fn once(&self, req: &Value) -> Result<Value, TransportError> {
        let found = match &self.endpoint {
            Some(p) => bridge::read_endpoint_at(p),
            None => bridge::read_endpoint(),
        };
        let Some((port, token)) = found else {
            return Err(TransportError::NoInstance(
                "no usable endpoint file — start slooper and tick MCP on in Settings > AUTOMATION".into(),
            ));
        };
        let (status, body) = bridge::forward_full(port, &token, req.to_string().as_bytes()).map_err(|e| {
            use std::io::ErrorKind::*;
            match e.kind() {
                ConnectionRefused | NotFound | AddrNotAvailable => {
                    TransportError::NoInstance(format!("connection to 127.0.0.1:{port} refused (stale endpoint file?)"))
                }
                _ => TransportError::Failed(format!("transport: {e}")),
            }
        })?;
        if status != 200 {
            return Err(TransportError::Failed(format!("HTTP {status} from the instance")));
        }
        let body = body.ok_or_else(|| TransportError::Failed("empty reply from the instance".into()))?;
        serde_json::from_slice(&body).map_err(|e| TransportError::Failed(format!("malformed reply: {e}")))
    }
}

impl Transport for HttpTransport {
    fn send(&mut self, req: &Value) -> Result<Value, TransportError> {
        send_with_retry(&mut || self.once(req), &mut || std::thread::sleep(BUSY_GAP))
    }
}

/// The MCP dispatcher on a live `App`, on the UI thread. The app's own
/// "run script file" action (v3580) and the pins use it.
pub(crate) struct InProcess<'a>(pub &'a mut crate::ui::App);

impl Transport for InProcess<'_> {
    fn send(&mut self, req: &Value) -> Result<Value, TransportError> {
        super::rpc::dispatch(req, self.0).ok_or_else(|| TransportError::Failed("the dispatcher returned no reply".into()))
    }
}

/// Waits `every_ms`, for every script a user runs.
pub(crate) struct RealSleep;

impl Sleeper for RealSleep {
    fn sleep_ms(&mut self, ms: u64) {
        std::thread::sleep(Duration::from_millis(ms));
    }
}

// ── the run ─────────────────────────────────────────────────────────────

/// Everything a run produced; `main_entry` only moves bytes.
#[derive(Debug, PartialEq)]
pub struct Outcome {
    pub stdout: String,
    pub stderr: String,
    pub exit: i32,
}

/// A failure that happened before/outside the interpreter: the log is the
/// closing `done` line (+ the error record) so `--out` always has a file.
fn early_fail(file: &str, e: &ScriptError, mode: LogMode) -> Outcome {
    let mut out = String::new();
    if mode != LogMode::None {
        out += &(error_record(e).to_string() + "\n");
    }
    out += &(json!({"done": true, "exit": e.exit.code(), "steps": 0}).to_string() + "\n");
    Outcome { stdout: out, stderr: e.render(file) + "\n", exit: e.exit.code() }
}

fn error_record(e: &ScriptError) -> Value {
    json!({"error": {"exit": e.exit.code(), "line": e.line, "message": e.message}})
}

/// `--dry-run --live`: compare the plan against the instance's own
/// `tools/list` (catches app/binary version skew) and read the
/// `mcp_read_only` latch to say whether the run would be refused.
fn live_check(plan: &Plan, tools: &[ToolDef], t: &mut dyn Transport) -> Result<Value, ScriptError> {
    let fail = |ex: ExitCode, m: String| ScriptError { line: 0, exit: ex, message: m };
    let tr = |e: TransportError| match e {
        TransportError::NoInstance(m) => fail(ExitCode::NoInstance, m),
        TransportError::Failed(m) => fail(ExitCode::Transport, m),
    };
    let list = t.send(&json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"})).map_err(tr)?;
    let live = list["result"]["tools"]
        .as_array()
        .ok_or_else(|| fail(ExitCode::Transport, "tools/list reply has no tools array".into()))?;
    let mut skew = Vec::new();
    for s in &plan.steps {
        let Some(def) = tools.iter().find(|d| d.name == s.tool) else { continue };
        match live.iter().find(|d| d["name"] == s.tool.as_str()) {
            None => skew.push(format!("`{}` is not served by the instance", s.tool)),
            Some(d) => {
                let a = &d["annotations"];
                if a["readOnlyHint"].as_bool() != Some(def.read) || a["destructiveHint"].as_bool() != Some(def.destructive) {
                    skew.push(format!("`{}` has different read/destructive flags on the instance", s.tool));
                }
            }
        }
    }
    if !skew.is_empty() {
        return Err(fail(ExitCode::Invalid, format!("app/binary version skew: {}", skew.join("; "))));
    }
    let r = t
        .send(&json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call",
                      "params": {"name": "settings.get", "arguments": {"name": "mcp_read_only"}}}))
        .map_err(tr)?;
    let latched = r["result"]["structuredContent"]["value"].as_bool().unwrap_or(false);
    let writes = plan.steps.iter().any(|s| s.mode != Mode::Read);
    Ok(json!({"live": true, "tools": live.len(), "latched": latched, "would_refuse": latched && writes}))
}

/// Run the whole CLI against `transport` with the offline `tools` table.
/// Pure of process state (no stdin/stdout/fs), so quick-tier pins can
/// drive it with a fake transport.
pub fn execute(cli: &Cli, script_text: &str, tools: &[ToolDef], transport: &mut dyn Transport) -> Outcome {
    let file = if cli.file == "-" { "<stdin>" } else { cli.file.as_str() };
    let parsed = match script::parse(script_text) {
        Ok(s) => s,
        Err(e) => return early_fail(file, &e, cli.log),
    };
    if cli.dry_run {
        let plan = match script::plan(&parsed, tools, &cli.vars, cli.max_mode) {
            Ok(p) => p,
            Err(e) => return early_fail(file, &e, cli.log),
        };
        let mut out = plan.render();
        if cli.live {
            match live_check(&plan, tools, transport) {
                Ok(rec) => {
                    out += &(rec.to_string() + "\n");
                    if rec["would_refuse"] == true {
                        return Outcome {
                            stdout: out,
                            stderr: format!("error: {file}: the instance's read-only latch is on — this script would be refused (exit 4)\n"),
                            exit: ExitCode::Latched.code(),
                        };
                    }
                }
                Err(e) => return early_fail(file, &e, cli.log),
            }
        }
        return Outcome { stdout: out, stderr: String::new(), exit: 0 };
    }
    let report =
        script::run_with_sleeper(&parsed, tools, &cli.vars, cli.max_mode, transport, &mut RealSleep);
    let mut log = report.render(cli.log);
    let mut stderr = String::new();
    if let Some(e) = &report.error {
        stderr = e.render(file) + "\n";
        if cli.log != LogMode::None {
            // The error record sits just before the closing `done` line.
            let cut = log.trim_end_matches('\n').rfind('\n').map_or(0, |i| i + 1);
            log.insert_str(cut, &(error_record(e).to_string() + "\n"));
        }
    }
    Outcome { stdout: log, stderr, exit: report.exit.code() }
}

/// `--out <file>`: the log bytes, plus the exit code in `<file>.exit` (the
/// Windows-safe channel, §8). Best-effort: a failed write is reported on
/// stderr but never changes the run's own exit code.
fn write_out(path: &std::path::Path, log: &str, exit: i32) -> std::io::Result<()> {
    std::fs::write(path, log)?;
    let mut name = path.as_os_str().to_owned();
    name.push(".exit");
    std::fs::write(PathBuf::from(name), format!("{exit}\n"))
}

// ── process entry ───────────────────────────────────────────────────────

/// stdout/stderr sinks. On Windows the exe is GUI-subsystem: with no
/// redirection the std handles are null, so attach the parent console
/// and write through `CONOUT$` (G13). Elsewhere: the std streams.
struct Sinks {
    out: Box<dyn Write>,
    err: Box<dyn Write>,
}

#[cfg(windows)]
fn sinks() -> Sinks {
    use windows::Win32::System::Console::{
        AttachConsole, GetStdHandle, ATTACH_PARENT_PROCESS, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE,
    };
    let dead = |h: windows::core::Result<windows::Win32::Foundation::HANDLE>| match h {
        Ok(h) => h.0.is_null() || h.is_invalid(),
        Err(_) => true,
    };
    // SAFETY: plain Win32 calls with constant arguments, no pointers.
    let (out_dead, err_dead) = unsafe { (dead(GetStdHandle(STD_OUTPUT_HANDLE)), dead(GetStdHandle(STD_ERROR_HANDLE))) };
    let console = || {
        std::fs::OpenOptions::new()
            .write(true)
            .open("CONOUT$")
            .ok()
            .map(|f| Box::new(f) as Box<dyn Write>)
    };
    if out_dead || err_dead {
        // Failure (no parent console: service, detached) leaves the std
        // streams: with an invalid handle std treats the write as a success
        // (io::stdio `handle_ebadf`, ERROR_INVALID_HANDLE) and drops the
        // bytes — the `--out` file + `.exit` sidecar is the reliable channel.
        let _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
    }
    Sinks {
        out: if out_dead { console() } else { None }.unwrap_or_else(|| Box::new(std::io::stdout())),
        err: if err_dead { console() } else { None }.unwrap_or_else(|| Box::new(std::io::stderr())),
    }
}

#[cfg(not(windows))]
fn sinks() -> Sinks {
    Sinks { out: Box::new(std::io::stdout()), err: Box::new(std::io::stderr()) }
}

/// The `--run-script` main: returns the process exit code (design §4).
pub fn main_entry(args: &[String]) -> i32 {
    let mut s = sinks();
    let cli = match parse_args(args) {
        Ok(c) => c,
        Err(m) => {
            let _ = writeln!(s.err, "error: --run-script: {m}");
            return ExitCode::Invalid.code();
        }
    };
    let text = if cli.file == "-" {
        let mut t = String::new();
        std::io::stdin().read_to_string(&mut t).map(|_| t)
    } else {
        std::fs::read_to_string(&cli.file)
    };
    let tools = tools::table();
    let mut transport = HttpTransport { endpoint: cli.endpoint.clone() };
    let outcome = match text {
        Ok(t) => execute(&cli, &t, &tools, &mut transport),
        Err(e) => {
            let err = ScriptError { line: 0, exit: ExitCode::Invalid, message: format!("cannot read script: {e}") };
            early_fail(&cli.file, &err, cli.log)
        }
    };
    let _ = s.out.write_all(outcome.stdout.as_bytes());
    let _ = s.out.flush();
    let _ = s.err.write_all(outcome.stderr.as_bytes());
    let _ = s.err.flush();
    if let Some(p) = &cli.out {
        if let Err(e) = write_out(p, &outcome.stdout, outcome.exit) {
            let _ = writeln!(s.err, "error: --out {}: {e}", p.display());
        }
    }
    outcome.exit
}

#[cfg(test)]
#[path = "script_cli/tests.rs"]
mod tests;
