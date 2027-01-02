//! v405 — the `.slscript` runner core (docs/SCRIPTING-DESIGN.md §3–§7;
//! card t_187e5ab5, SCRIPT series slice a).
//!
//! A script is DATA (JSON Lines): a header + `call` / `set` / `assert`
//! steps that drive the SAME surface the MCP exposes. The interpreter is
//! generic over a [`Transport`]. Both transports live in `script_cli.rs`: HTTP
//! for `--run-script` (t_68f91f62), and `InProcess`, which runs it through the
//! real dispatcher (`rpc::dispatch`) on a live `App` — never around it.
//! `for`/`poll` loops are parsed here.
//!
//! Pipeline: [`parse`] (line numbers kept) → [`plan`] (= full static
//! validation: tool table, schema, mode, self-protection, variables; also
//! the `--dry-run` planner) → [`run`] (strictly ordered, one request in
//! flight, ids `1..n`, stop at the first failure). Everything is
//! deterministic: no clock, RNG, env or filesystem is readable by a
//! script, and `serde_json` object keys serialize sorted (no
//! `preserve_order` feature anywhere in the tree — `cargo tree -e features -i
//! serde_json` shows only default+std), so identical (script, vars) produce a
//! byte-identical request stream and call log (pin
//! `v405_script_determinism_two_runs_byte_identical_logs`).

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Map, Value};

use super::tools::ToolDef;

/// Whole-script cap on steps (design §3).
const MAX_STEPS: usize = 10_000;
/// Loop caps (design §3): iterations per `for`, nesting depth.
const MAX_LOOP_ITERS: usize = 4096;
const MAX_LOOP_DEPTH: usize = 4;
/// `poll` bounds so a script's worst-case wall time is finite
/// (1000 attempts x 10 s): attempts and the fixed interval.
const MAX_POLL_ATTEMPTS: u64 = 1000;
const MAX_POLL_EVERY_MS: u64 = 10_000;
/// A poll without `every_ms` waits this long between attempts.
const POLL_EVERY_DEFAULT_MS: u64 = 250;
/// `settings.set` names a script must never touch (design §7 layer 4).
const PROTECTED_SETTINGS: [&str; 3] = ["mcp_enabled", "mcp_port", "mcp_read_only"];

// ── vocabulary ──────────────────────────────────────────────────────────

/// Declared script scope (§7). Ordered: `Read < Write < Destructive`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Mode {
    Read,
    Write,
    Destructive,
}

impl Mode {
    pub fn parse(s: &str) -> Option<Mode> {
        match s {
            "read" => Some(Mode::Read),
            "write" => Some(Mode::Write),
            "destructive" => Some(Mode::Destructive),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Mode::Read => "read",
            Mode::Write => "write",
            Mode::Destructive => "destructive",
        }
    }
    /// The mode a tool needs, from its DECLARED flags (never its name).
    fn of_tool(t: &ToolDef) -> Mode {
        if t.destructive {
            Mode::Destructive
        } else if t.read {
            Mode::Read
        } else {
            Mode::Write
        }
    }
}

/// Process exit codes (§4). First failure wins — a script stops there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExitCode {
    Ok = 0,
    /// A call failed (`isError`, or JSON-RPC -32601/-32602 at runtime).
    CallFailed = 1,
    /// Script invalid / usage — nothing was executed.
    Invalid = 2,
    /// No usable live instance.
    NoInstance = 3,
    /// The app's read-only latch refused a write (-32003).
    Latched = 4,
    /// Transport / UI-thread trouble (-32002, -32000, malformed reply…).
    Transport = 5,
    /// An `expect` / `assert` condition (or an unresolvable reference) failed,
    /// or a loop's live list was not a list of at most `max` items.
    Expect = 6,
}

impl ExitCode {
    pub fn code(self) -> i32 {
        self as i32
    }
}

/// A failure tied to a script line (0 = not tied to a line).
#[derive(Clone, Debug, PartialEq)]
pub struct ScriptError {
    pub line: usize,
    pub exit: ExitCode,
    pub message: String,
}

impl ScriptError {
    fn new(line: usize, exit: ExitCode, message: impl Into<String>) -> Self {
        ScriptError { line, exit, message: message.into() }
    }
    fn invalid(line: usize, message: impl Into<String>) -> Self {
        Self::new(line, ExitCode::Invalid, message)
    }
    /// The stderr line (§4): `error: <script>:<line>: <message>`.
    pub fn render(&self, file: &str) -> String {
        if self.line == 0 {
            format!("error: {file}: {}", self.message)
        } else {
            format!("error: {file}:{}: {}", self.line, self.message)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    Eq,
    Ne,
    Gt,
    Gte,
    Lt,
    Lte,
    Exists,
}

const OPS: [(&str, Op); 7] = [
    ("eq", Op::Eq),
    ("ne", Op::Ne),
    ("gt", Op::Gt),
    ("gte", Op::Gte),
    ("lt", Op::Lt),
    ("lte", Op::Lte),
    ("exists", Op::Exists),
];

#[derive(Clone, Debug)]
enum Subject {
    /// `expect`: a dotted path into the call's `structuredContent`.
    Path(String),
    /// `assert`: a `$name.path` reference into captures/variables.
    Ref(String),
}

#[derive(Clone, Debug)]
pub struct Cond {
    subject: Subject,
    op: Op,
    operand: Value,
}

#[derive(Clone, Debug)]
pub enum Step {
    Call { tool: String, args: Value, capture: Option<String>, expect: Vec<Cond>, optional: bool },
    /// v417: ONE logical step — a READ tool repeated every `every_ms` until
    /// every `until` condition holds, at most `max` attempts (design §3/§5.3).
    Poll { tool: String, args: Value, until: Vec<Cond>, every_ms: u64, max: u64, capture: Option<String> },
    /// v417: a loop variable binding, emitted by `for` expansion at parse
    /// time (silent: no log record, no seq).
    Bind { name: String, value: Value },
    /// v3120: a `for` over a list that is a `$name.path` reference. It cannot
    /// be expanded at parse time, so the declared `max` bounds it instead:
    /// the step cap charges `max` iterations, and a longer list is a failure
    /// before its first iteration. `list` is always one bare reference.
    Each { var: String, list: Value, max: usize, body: Vec<Line> },
    Set { name: String, value: Value },
    Assert { conds: Vec<Cond> },
}

#[derive(Clone, Debug)]
pub struct Line {
    pub no: usize,
    pub step: Step,
}

#[derive(Clone, Debug)]
pub struct Header {
    pub mode: Mode,
    pub name: String,
    pub vars: BTreeMap<String, Value>,
}

#[derive(Clone, Debug)]
pub struct Script {
    pub header: Header,
    pub steps: Vec<Line>,
}

// ── parsing ─────────────────────────────────────────────────────────────

fn is_ident(s: &str) -> bool {
    let mut c = s.chars();
    matches!(c.next(), Some(f) if f.is_ascii_alphabetic() || f == '_')
        && c.all(|x| x.is_ascii_alphanumeric() || x == '_')
}

/// An open `for` while parsing: its body is collected, then expanded
/// STATICALLY in index order (design §5 rule 5) when its `end` arrives. A
/// loop over a reference becomes one [`Step::Each`] instead.
struct Frame {
    var: String,
    over: Over,
    line: usize,
    body: Vec<Line>,
    /// Worst-case step count of `body` (see [`pending_cost`]).
    cost: usize,
}

/// What a `for` iterates.
enum Over {
    /// `range` or a literal `in` list: expanded at parse time.
    Values(Vec<Value>),
    /// v3120: `in` is a reference, resolved when the loop is reached.
    List { list: Value, max: usize },
}

/// What one source line means to the parser.
enum Parsed {
    Skip,
    Step(Step),
    For { var: String, over: Over },
    End,
}

/// Steps the script can reach so far, every [`Step::Each`] charged at its
/// `max` — so the whole-script cap holds before anything runs.
fn pending_cost(top: usize, frames: &[Frame]) -> usize {
    frames.iter().fold(top, |n, f| n.saturating_add(f.cost))
}

/// Parse a `.slscript` text. Blank lines and `#` comment lines are
/// ignored but still count for line numbers; `\r\n` and a leading BOM
/// (Windows editors) are fine. `for`/`end` loops over literal values are
/// expanded here (every cloned body step keeps its SOURCE line); a loop over
/// a reference stays one [`Step::Each`].
pub fn parse(text: &str) -> Result<Script, ScriptError> {
    let text = text.trim_start_matches('\u{feff}');
    let mut header: Option<Header> = None;
    let mut steps: Vec<Line> = Vec::new();
    let mut frames: Vec<Frame> = Vec::new();
    let mut cost = 0usize;
    let too_big = |no: usize| ScriptError::invalid(no, format!("script exceeds {MAX_STEPS} steps (after loop expansion)"));
    for (i, raw) in text.lines().enumerate() {
        let no = i + 1;
        let t = raw.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        let v: Value = serde_json::from_str(t)
            .map_err(|e| ScriptError::invalid(no, format!("invalid JSON: {e}")))?;
        let Value::Object(o) = v else {
            return Err(ScriptError::invalid(no, "each line must be a JSON object"));
        };
        let Some(h) = header.as_ref() else {
            header = Some(parse_header(no, &o)?);
            continue;
        };
        match parse_step(no, &o)? {
            Parsed::Skip => {}
            Parsed::Step(step) => {
                match frames.last_mut() {
                    Some(f) => {
                        f.body.push(Line { no, step });
                        f.cost += 1;
                    }
                    None => {
                        steps.push(Line { no, step });
                        cost += 1;
                    }
                }
                if pending_cost(cost, &frames) > MAX_STEPS {
                    return Err(too_big(no));
                }
            }
            Parsed::For { var, over } => {
                if frames.len() >= MAX_LOOP_DEPTH {
                    return Err(ScriptError::invalid(no, format!("loops nest at most {MAX_LOOP_DEPTH} deep")));
                }
                if h.vars.contains_key(&var) || frames.iter().any(|f| f.var == var) {
                    return Err(ScriptError::invalid(
                        no,
                        format!("loop variable `{var}` would shadow a header var or an enclosing loop variable"),
                    ));
                }
                frames.push(Frame { var, over, line: no, body: Vec::new(), cost: 0 });
            }
            Parsed::End => {
                let f = frames
                    .pop()
                    .ok_or_else(|| ScriptError::invalid(no, "`end` without a matching `for`"))?;
                // Size check BEFORE cloning anything (4096^4 must never allocate).
                let times = match &f.over {
                    Over::Values(v) => v.len(),
                    Over::List { max, .. } => *max,
                };
                let add = times.saturating_mul(f.cost.saturating_add(1));
                if pending_cost(cost, &frames).saturating_add(add) > MAX_STEPS {
                    return Err(too_big(f.line));
                }
                let out = match f.over {
                    Over::Values(values) => {
                        let mut out = Vec::with_capacity(values.len() * (f.body.len() + 1));
                        for value in values {
                            out.push(Line { no: f.line, step: Step::Bind { name: f.var.clone(), value } });
                            out.extend(f.body.iter().cloned());
                        }
                        out
                    }
                    Over::List { list, max } => {
                        vec![Line { no: f.line, step: Step::Each { var: f.var, list, max, body: f.body } }]
                    }
                };
                match frames.last_mut() {
                    Some(p) => {
                        p.body.extend(out);
                        p.cost += add;
                    }
                    None => {
                        steps.extend(out);
                        cost += add;
                    }
                }
            }
        }
    }
    if let Some(f) = frames.last() {
        return Err(ScriptError::invalid(f.line, "`for` is never closed by an `end`"));
    }
    let header = header.ok_or_else(|| ScriptError::invalid(0, "empty script: a header line is required"))?;
    Ok(Script { header, steps })
}

fn only_keys(no: usize, o: &Map<String, Value>, allowed: &[&str], what: &str) -> Result<(), ScriptError> {
    for k in o.keys() {
        if !allowed.contains(&k.as_str()) {
            return Err(ScriptError::invalid(
                no,
                format!("unknown key `{k}` in {what} (allowed: {})", allowed.join(", ")),
            ));
        }
    }
    Ok(())
}

fn parse_header(no: usize, o: &Map<String, Value>) -> Result<Header, ScriptError> {
    if o.get("slscript").and_then(|v| v.as_u64()) != Some(1) {
        return Err(ScriptError::invalid(
            no,
            "the first line must be the header {\"slscript\":1,\"mode\":\"read|write|destructive\"}",
        ));
    }
    only_keys(no, o, &["slscript", "mode", "name", "vars"], "the header")?;
    let mode = o
        .get("mode")
        .and_then(|m| m.as_str())
        .and_then(Mode::parse)
        .ok_or_else(|| ScriptError::invalid(no, "header needs \"mode\": \"read\" | \"write\" | \"destructive\""))?;
    let name = match o.get("name") {
        None => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(_) => return Err(ScriptError::invalid(no, "header \"name\" must be a string")),
    };
    let mut vars = BTreeMap::new();
    match o.get("vars") {
        None => {}
        Some(Value::Object(m)) => {
            for (k, v) in m {
                if !is_ident(k) {
                    return Err(ScriptError::invalid(no, format!("variable name `{k}` is not an identifier")));
                }
                vars.insert(k.clone(), v.clone());
            }
        }
        Some(_) => return Err(ScriptError::invalid(no, "header \"vars\" must be an object")),
    }
    Ok(Header { mode, name, vars })
}

fn parse_conds(no: usize, v: &Value, key: &str, what: &str) -> Result<Vec<Cond>, ScriptError> {
    let Value::Array(items) = v else {
        return Err(ScriptError::invalid(no, format!("`{what}` must be an array of condition objects")));
    };
    let mut out = Vec::new();
    for item in items {
        let Value::Object(o) = item else {
            return Err(ScriptError::invalid(no, format!("each `{what}` condition must be an object")));
        };
        let subj = o
            .get(key)
            .and_then(|s| s.as_str())
            .ok_or_else(|| ScriptError::invalid(no, format!("each `{what}` condition needs a string \"{key}\"")))?;
        let mut hit: Option<(Op, Value)> = None;
        for (k, v) in o {
            if k == key {
                continue;
            }
            match OPS.iter().find(|(n, _)| n == k) {
                Some((_, op)) if hit.is_none() => hit = Some((*op, v.clone())),
                Some(_) => {
                    return Err(ScriptError::invalid(no, format!("a `{what}` condition takes exactly ONE operator")))
                }
                None => {
                    return Err(ScriptError::invalid(
                        no,
                        format!("unknown key `{k}` in a `{what}` condition (operators: eq ne gt gte lt lte exists)"),
                    ))
                }
            }
        }
        let (op, operand) = hit.ok_or_else(|| {
            ScriptError::invalid(no, format!("a `{what}` condition needs an operator (eq ne gt gte lt lte exists)"))
        })?;
        if op == Op::Exists && !operand.is_boolean() {
            return Err(ScriptError::invalid(no, "`exists` takes true or false"));
        }
        let subject = if key == "path" { Subject::Path(subj.to_string()) } else { Subject::Ref(subj.to_string()) };
        out.push(Cond { subject, op, operand });
    }
    Ok(out)
}

fn parse_step(no: usize, o: &Map<String, Value>) -> Result<Parsed, ScriptError> {
    const KINDS: [&str; 7] = ["call", "poll", "set", "assert", "for", "end", "note"];
    let kinds: Vec<&str> = KINDS.iter().copied().filter(|k| o.contains_key(*k)).collect();
    let kind = match kinds.as_slice() {
        [k] => *k,
        [] => {
            return Err(ScriptError::invalid(
                no,
                "a step needs one of: call, poll, set, assert, for, end, note",
            ))
        }
        _ => return Err(ScriptError::invalid(no, format!("a step line has ONE kind, found: {}", kinds.join(", ")))),
    };
    match kind {
        "call" => {
            only_keys(no, o, &["call", "args", "as", "expect", "optional"], "a call step")?;
            let tool = o["call"]
                .as_str()
                .ok_or_else(|| ScriptError::invalid(no, "\"call\" must be a tool name string"))?
                .to_string();
            let args = match o.get("args") {
                None => json!({}),
                Some(v @ Value::Object(_)) => v.clone(),
                Some(_) => return Err(ScriptError::invalid(no, "\"args\" must be an object")),
            };
            let capture = match o.get("as") {
                None => None,
                Some(Value::String(s)) if is_ident(s) => Some(s.clone()),
                Some(_) => return Err(ScriptError::invalid(no, "\"as\" must be an identifier string")),
            };
            let expect = match o.get("expect") {
                None => Vec::new(),
                Some(v) => parse_conds(no, v, "path", "expect")?,
            };
            let optional = match o.get("optional") {
                None => false,
                Some(Value::Bool(b)) => *b,
                Some(_) => return Err(ScriptError::invalid(no, "\"optional\" must be true or false")),
            };
            Ok(Parsed::Step(Step::Call { tool, args, capture, expect, optional }))
        }
        "set" => {
            only_keys(no, o, &["set", "value"], "a set step")?;
            let name = o["set"].as_str().filter(|s| is_ident(s)).ok_or_else(|| {
                ScriptError::invalid(no, "\"set\" must be an identifier string")
            })?;
            let value = o
                .get("value")
                .cloned()
                .ok_or_else(|| ScriptError::invalid(no, "a set step needs \"value\""))?;
            Ok(Parsed::Step(Step::Set { name: name.to_string(), value }))
        }
        "assert" => {
            only_keys(no, o, &["assert"], "an assert step")?;
            Ok(Parsed::Step(Step::Assert { conds: parse_conds(no, &o["assert"], "ref", "assert")? }))
        }
        "note" => {
            only_keys(no, o, &["note"], "a note")?;
            if !o["note"].is_string() {
                return Err(ScriptError::invalid(no, "\"note\" must be a string"));
            }
            Ok(Parsed::Skip)
        }
        "poll" => {
            only_keys(no, o, &["poll", "args", "until", "every_ms", "max", "as"], "a poll step")?;
            let tool = o["poll"]
                .as_str()
                .ok_or_else(|| ScriptError::invalid(no, "\"poll\" must be a tool name string"))?
                .to_string();
            let args = match o.get("args") {
                None => json!({}),
                Some(v @ Value::Object(_)) => v.clone(),
                Some(_) => return Err(ScriptError::invalid(no, "\"args\" must be an object")),
            };
            let until = match o.get("until") {
                Some(v) => parse_conds(no, v, "path", "until")?,
                None => return Err(ScriptError::invalid(no, "a poll step needs \"until\": [conditions]")),
            };
            if until.is_empty() {
                return Err(ScriptError::invalid(no, "a poll `until` needs at least one condition"));
            }
            let every_ms = match o.get("every_ms") {
                None => POLL_EVERY_DEFAULT_MS,
                Some(v) => v.as_u64().filter(|n| *n <= MAX_POLL_EVERY_MS).ok_or_else(|| {
                    ScriptError::invalid(no, format!("poll \"every_ms\" must be an integer 0..={MAX_POLL_EVERY_MS}"))
                })?,
            };
            let max = match o.get("max") {
                Some(v) => v.as_u64().filter(|n| (1..=MAX_POLL_ATTEMPTS).contains(n)).ok_or_else(|| {
                    ScriptError::invalid(no, format!("poll \"max\" must be an integer 1..={MAX_POLL_ATTEMPTS}"))
                })?,
                None => return Err(ScriptError::invalid(no, "a poll step needs an explicit \"max\" attempt bound")),
            };
            let capture = match o.get("as") {
                None => None,
                Some(Value::String(s)) if is_ident(s) => Some(s.clone()),
                Some(_) => return Err(ScriptError::invalid(no, "\"as\" must be an identifier string")),
            };
            Ok(Parsed::Step(Step::Poll { tool, args, until, every_ms, max, capture }))
        }
        "for" => {
            // `max` belongs to the reference form only; the literal forms keep
            // their exact v1 grammar (and messages).
            let list = o.get("in").filter(|v| v.is_string());
            let keys: &[&str] = if list.is_some() { &["for", "in", "max"] } else { &["for", "range", "in"] };
            only_keys(no, o, keys, "a for step")?;
            let var = o["for"]
                .as_str()
                .filter(|s| is_ident(s))
                .ok_or_else(|| ScriptError::invalid(no, "\"for\" must be an identifier string"))?
                .to_string();
            if let Some(list) = list {
                if !is_bare_ref(list) {
                    return Err(ScriptError::invalid(no, "\"in\" takes a list or exactly one `$name.path` reference"));
                }
                let max = o
                    .get("max")
                    .and_then(|v| v.as_u64())
                    .filter(|n| (1..=MAX_LOOP_ITERS as u64).contains(n))
                    .ok_or_else(|| {
                        ScriptError::invalid(
                            no,
                            format!("a loop over a reference needs \"max\": an integer 1..={MAX_LOOP_ITERS}"),
                        )
                    })?;
                return Ok(Parsed::For { var, over: Over::List { list: list.clone(), max: max as usize } });
            }
            let values = match (o.get("range"), o.get("in")) {
                (Some(Value::Array(r)), None) => match r.as_slice() {
                    [a, b] => match (a.as_i64(), b.as_i64()) {
                        (Some(a), Some(b)) if b >= a => {
                            let n = (b as i128 - a as i128) as u128;
                            if n > MAX_LOOP_ITERS as u128 {
                                return Err(ScriptError::invalid(no, format!("a loop runs at most {MAX_LOOP_ITERS} iterations, this range has {n}")));
                            }
                            (a..b).map(|i| json!(i)).collect()
                        }
                        _ => return Err(ScriptError::invalid(no, "\"range\" is [start, end) with integer start <= end")),
                    },
                    _ => return Err(ScriptError::invalid(no, "\"range\" is [start, end) with integer start <= end")),
                },
                (None, Some(Value::Array(l))) => {
                    if l.len() > MAX_LOOP_ITERS {
                        return Err(ScriptError::invalid(no, format!("a loop runs at most {MAX_LOOP_ITERS} iterations, this list has {}", l.len())));
                    }
                    l.clone()
                }
                _ => return Err(ScriptError::invalid(no, "a for step needs exactly one of \"range\": [a, b) or \"in\": [values…]")),
            };
            Ok(Parsed::For { var, over: Over::Values(values) })
        }
        "end" => {
            only_keys(no, o, &["end"], "an end step")?;
            if o["end"] != Value::Bool(true) {
                return Err(ScriptError::invalid(no, "write the loop terminator as {\"end\":true}"));
            }
            Ok(Parsed::End)
        }
        _ => unreachable!("kind is one of KINDS"),
    }
}

// ── substitution ($name, $name.path, ${name.path}, $$) ──────────────────

enum Tok {
    Lit(String),
    Ref { name: String, path: Vec<String>, braced: bool },
}

/// `name(.seg)*` at the start of `s`; returns (name, path, bytes consumed).
fn ref_spec(s: &str) -> Option<(String, Vec<String>, usize)> {
    let b = s.as_bytes();
    let first = *b.first()?;
    if !(first.is_ascii_alphabetic() || first == b'_') {
        return None;
    }
    let mut i = 1;
    while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
        i += 1;
    }
    let name = s[..i].to_string();
    let mut path = Vec::new();
    while i < b.len() && b[i] == b'.' {
        let mut j = i + 1;
        while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == b'_') {
            j += 1;
        }
        if j == i + 1 {
            break;
        }
        path.push(s[i + 1..j].to_string());
        i = j;
    }
    Some((name, path, i))
}

fn tokenize(s: &str) -> Result<Vec<Tok>, String> {
    if let Some(rest) = s.strip_prefix('$') {
        if let Some((name, path, used)) = ref_spec(rest) {
            if used == rest.len() {
                return Ok(vec![Tok::Ref { name, path, braced: false }]);
            }
        }
    }
    let mut out = Vec::new();
    let mut lit = String::new();
    let mut rest = s;
    while let Some(p) = rest.find('$') {
        lit.push_str(&rest[..p]);
        let after = &rest[p + 1..];
        if let Some(a) = after.strip_prefix('$') {
            lit.push('$');
            rest = a;
        } else if let Some(a) = after.strip_prefix('{') {
            let end = a.find('}').ok_or_else(|| format!("unterminated `${{` in {s:?}"))?;
            let inner = &a[..end];
            match ref_spec(inner) {
                Some((name, path, used)) if used == inner.len() => {
                    if !lit.is_empty() {
                        out.push(Tok::Lit(std::mem::take(&mut lit)));
                    }
                    out.push(Tok::Ref { name, path, braced: true });
                }
                _ => return Err(format!("`${{{inner}}}` is not a variable reference")),
            }
            rest = &a[end + 1..];
        } else {
            lit.push('$');
            rest = after;
        }
    }
    lit.push_str(rest);
    if !lit.is_empty() || out.is_empty() {
        out.push(Tok::Lit(lit));
    }
    Ok(out)
}

/// Exactly one `$name.path` reference, nothing around it.
fn is_bare_ref(v: &Value) -> bool {
    let toks = v.as_str().map(tokenize);
    matches!(toks, Some(Ok(t)) if matches!(t.as_slice(), [Tok::Ref { braced: false, .. }]))
}

fn has_ref(v: &Value) -> bool {
    match v {
        Value::String(s) => tokenize(s).map(|t| t.iter().any(|x| matches!(x, Tok::Ref { .. }))).unwrap_or(true),
        Value::Array(a) => a.iter().any(has_ref),
        Value::Object(o) => o.values().any(has_ref),
        _ => false,
    }
}

struct Env {
    /// Header vars + `--var` overrides + `set` + (live) captures.
    vals: BTreeMap<String, Value>,
    /// Plan time only: names whose value exists only at run time (captures).
    runtime: BTreeSet<String>,
}

impl Env {
    fn knows(&self, name: &str) -> bool {
        self.vals.contains_key(name) || self.runtime.contains(name)
    }

    /// Plan time: `name` holds a value only the run knows.
    fn set_pending(&mut self, name: &str) {
        self.vals.remove(name);
        self.runtime.insert(name.to_string());
    }

    fn forget(&mut self, name: &str) {
        self.vals.remove(name);
        self.runtime.remove(name);
    }

    fn set(&mut self, name: &str, value: Value) {
        self.runtime.remove(name);
        self.vals.insert(name.to_string(), value);
    }
}

enum Look {
    Found(Value),
    Absent,
    /// Plan time: a runtime-only name (rendered `<$name.path>`).
    Pending,
}

fn render_ref(name: &str, path: &[String]) -> String {
    let mut s = format!("<${name}");
    for p in path {
        s.push('.');
        s.push_str(p);
    }
    s.push('>');
    s
}

fn step_into<'a>(v: &'a Value, seg: &str) -> Option<&'a Value> {
    match v {
        Value::Object(o) => o.get(seg),
        Value::Array(a) => seg.parse::<usize>().ok().and_then(|i| a.get(i)),
        _ => None,
    }
}

fn lookup(env: &Env, name: &str, path: &[String]) -> Result<Look, String> {
    if env.runtime.contains(name) {
        return Ok(Look::Pending);
    }
    let Some(root) = env.vals.get(name) else {
        return Err(format!("unknown variable `${name}`"));
    };
    let mut cur = root;
    for seg in path {
        match step_into(cur, seg) {
            Some(n) => cur = n,
            None => return Ok(Look::Absent),
        }
    }
    Ok(Look::Found(cur.clone()))
}

/// Resolve every reference in `v`. Returns the value and whether any
/// plan-time placeholder was substituted. An absent path is an error here.
fn resolve(v: &Value, env: &Env) -> Result<(Value, bool), String> {
    match v {
        Value::String(s) => {
            let toks = tokenize(s)?;
            let mut pending = false;
            if let [Tok::Ref { name, path, braced: false }] = toks.as_slice() {
                return match lookup(env, name, path)? {
                    Look::Found(x) => Ok((x, false)),
                    Look::Pending => Ok((json!(render_ref(name, path)), true)),
                    Look::Absent => Err(format!("`{}` does not resolve (path absent)", render_ref(name, path))),
                };
            }
            let mut out = String::new();
            for t in &toks {
                match t {
                    Tok::Lit(l) => out.push_str(l),
                    Tok::Ref { name, path, .. } => match lookup(env, name, path)? {
                        Look::Found(Value::String(x)) => out.push_str(&x),
                        Look::Found(x @ (Value::Number(_) | Value::Bool(_))) => out.push_str(&x.to_string()),
                        Look::Found(_) => {
                            return Err(format!("`{}` is not a scalar; it cannot be interpolated", render_ref(name, path)))
                        }
                        Look::Pending => {
                            pending = true;
                            out.push_str(&render_ref(name, path));
                        }
                        Look::Absent => {
                            return Err(format!("`{}` does not resolve (path absent)", render_ref(name, path)))
                        }
                    },
                }
            }
            Ok((Value::String(out), pending))
        }
        Value::Array(a) => {
            let mut out = Vec::with_capacity(a.len());
            let mut p = false;
            for x in a {
                let (r, q) = resolve(x, env)?;
                p |= q;
                out.push(r);
            }
            Ok((Value::Array(out), p))
        }
        Value::Object(o) => {
            let mut out = Map::new();
            let mut p = false;
            for (k, x) in o {
                let (r, q) = resolve(x, env)?;
                p |= q;
                out.insert(k.clone(), r);
            }
            Ok((Value::Object(out), p))
        }
        other => Ok((other.clone(), false)),
    }
}

// ── schema check (required keys, JSON types, enum, minimum/maximum) ─────

fn type_ok(t: &str, v: &Value) -> bool {
    match t {
        "string" => v.is_string(),
        "integer" => v.is_i64() || v.is_u64(),
        "number" => v.is_number(),
        "boolean" => v.is_boolean(),
        "array" => v.is_array(),
        "object" => v.is_object(),
        "null" => v.is_null(),
        _ => true,
    }
}

fn check_schema(tool: &ToolDef, args: &Value) -> Result<(), String> {
    let obj = args.as_object().ok_or("arguments must be an object")?;
    if let Some(req) = tool.schema.get("required").and_then(|r| r.as_array()) {
        for k in req.iter().filter_map(|k| k.as_str()) {
            if !obj.contains_key(k) {
                return Err(format!("`{}` requires the argument `{k}`", tool.name));
            }
        }
    }
    let Some(props) = tool.schema.get("properties").and_then(|p| p.as_object()) else {
        return Ok(());
    };
    for (k, v) in obj {
        let Some(p) = props.get(k) else { continue };
        if has_ref(v) {
            continue; // checked by the tool at run time
        }
        match p.get("type") {
            Some(Value::String(t)) if !type_ok(t, v) => {
                return Err(format!("`{}` argument `{k}` must be {t}, got {v}", tool.name))
            }
            Some(Value::Array(ts)) if !ts.iter().filter_map(|t| t.as_str()).any(|t| type_ok(t, v)) => {
                return Err(format!("`{}` argument `{k}` has the wrong JSON type: {v}", tool.name))
            }
            _ => {}
        }
        if let Some(en) = p.get("enum").and_then(|e| e.as_array()) {
            if !en.contains(v) {
                return Err(format!("`{}` argument `{k}` must be one of {}", tool.name, Value::Array(en.clone())));
            }
        }
        if let Some(n) = v.as_f64() {
            if let Some(m) = p.get("minimum").and_then(|m| m.as_f64()) {
                if n < m {
                    return Err(format!("`{}` argument `{k}` must be >= {m}, got {n}", tool.name));
                }
            }
            if let Some(m) = p.get("maximum").and_then(|m| m.as_f64()) {
                if n > m {
                    return Err(format!("`{}` argument `{k}` must be <= {m}, got {n}", tool.name));
                }
            }
        }
    }
    Ok(())
}

fn protected_setting(tool: &str, resolved_args: &Value) -> Option<String> {
    if tool != "settings.set" {
        return None;
    }
    let n = resolved_args.get("name")?.as_str()?;
    PROTECTED_SETTINGS.contains(&n).then(|| n.to_string())
}

// ── validation + dry-run planner ────────────────────────────────────────

#[derive(Clone, Debug)]
pub struct PlanStep {
    pub seq: usize,
    pub line: usize,
    pub tool: String,
    /// Arguments after static substitution; references that depend on a
    /// live result print as `<$name.path>`.
    pub args: Value,
    pub mode: Mode,
    pub idempotent: bool,
    /// v417: this call is a `poll` (repeated until its condition holds).
    pub poll: bool,
    /// v3120: the loops over a live result this call sits in, outermost
    /// first. Such a call is planned ONCE and runs up to `max` times per loop.
    each: Vec<PlanLoop>,
}

/// v3120: a loop whose list exists only at run time.
#[derive(Clone, Debug)]
struct PlanLoop {
    var: String,
    /// The list as the plan prints references: `<$name.path>`.
    list: Value,
    max: usize,
}

#[derive(Clone, Debug)]
pub struct Plan {
    pub name: String,
    pub vars: BTreeMap<String, Value>,
    pub steps: Vec<PlanStep>,
    /// The highest mode any step needs.
    pub mode_required: Mode,
}

impl PlanStep {
    /// How often a run can make this call: above 1 only in a loop over a live
    /// result.
    pub(crate) fn max_runs(&self) -> usize {
        self.each.iter().map(|l| l.max).product()
    }
}

impl Plan {
    /// The most calls a run can make (each `poll` counts once).
    pub(crate) fn max_calls(&self) -> usize {
        self.steps.iter().map(PlanStep::max_runs).sum()
    }

    /// JSONL plan: header, one record per call, a closing summary line.
    pub fn render(&self) -> String {
        let mut out = Vec::new();
        out.push(json!({"plan": true, "slscript": 1, "name": self.name, "vars": self.vars}));
        for s in &self.steps {
            let mut rec = json!({
                "seq": s.seq, "line": s.line, "call": s.tool, "args": s.args,
                "mode": s.mode.name(), "idempotent": s.idempotent,
            });
            if s.poll {
                rec["poll"] = json!(true);
            }
            if !s.each.is_empty() {
                rec["each"] = s.each.iter().map(|l| json!({"for": l.var, "in": l.list, "max": l.max})).collect();
            }
            out.push(rec);
        }
        let mut done = json!({
            "plan_done": true, "calls": self.steps.len(),
            "mode_required": self.mode_required.name(), "exit": 0,
        });
        // Only a loop over a live result makes the two counts differ.
        if self.steps.iter().any(|s| !s.each.is_empty()) {
            done["max_calls"] = json!(self.max_calls());
        }
        out.push(done);
        out.iter().map(|v| v.to_string() + "\n").collect()
    }
}

/// Header vars with `--var` overrides applied (an override must name a
/// declared var — a typo is a usage error, never a silent no-op).
fn effective_vars(script: &Script, overrides: &BTreeMap<String, Value>) -> Result<BTreeMap<String, Value>, ScriptError> {
    let mut vars = script.header.vars.clone();
    for (k, v) in overrides {
        if !vars.contains_key(k) {
            return Err(ScriptError::invalid(0, format!("--var `{k}` is not declared in the script header \"vars\"")));
        }
        vars.insert(k.clone(), v.clone());
    }
    Ok(vars)
}

fn find_tool<'a>(tools: &'a [ToolDef], name: &str) -> Option<&'a ToolDef> {
    tools.iter().find(|t| t.name == name)
}

/// Full static validation (all of it runs before the first call: a typo
/// never leaves a half-applied project). Also the `--dry-run` planner.
pub fn plan(
    script: &Script,
    tools: &[ToolDef],
    overrides: &BTreeMap<String, Value>,
    max_mode: Mode,
) -> Result<Plan, ScriptError> {
    let vars = effective_vars(script, overrides)?;
    let mut env = Env { vals: vars.clone(), runtime: BTreeSet::new() };
    let mut p = Planner { tools, mode: script.header.mode, max_mode, steps: Vec::new(), each: Vec::new() };
    p.walk(&script.steps, &mut env)?;
    let mode_required = p.steps.iter().map(|s| s.mode).max().unwrap_or(Mode::Read);
    Ok(Plan { name: script.header.name.clone(), vars, steps: p.steps, mode_required })
}

/// [`plan`]'s walk over the (possibly nested) steps.
struct Planner<'a> {
    tools: &'a [ToolDef],
    mode: Mode,
    max_mode: Mode,
    steps: Vec<PlanStep>,
    /// The enclosing loops over a live result, outermost first.
    each: Vec<PlanLoop>,
}

impl Planner<'_> {
    fn walk(&mut self, lines: &[Line], env: &mut Env) -> Result<(), ScriptError> {
        for l in lines {
            let bad = |m: String| ScriptError::invalid(l.no, m);
            match &l.step {
                Step::Call { tool, args, capture, expect, .. } | Step::Poll { tool, args, capture, until: expect, .. } => {
                    let is_poll = matches!(&l.step, Step::Poll { .. });
                    let def = find_tool(self.tools, tool)
                        .ok_or_else(|| bad(format!("unknown tool `{tool}` (tools/list has the live registry)")))?;
                    let mode = Mode::of_tool(def);
                    if is_poll && mode != Mode::Read {
                        return Err(bad(format!(
                            "`poll` repeats a call, so it only accepts READ tools; `{tool}` is a {} tool (use a `call`)",
                            mode.name()
                        )));
                    }
                    if mode > self.mode {
                        return Err(bad(format!(
                            "`{tool}` is a {} tool but the script header declares mode \"{}\"",
                            mode.name(),
                            self.mode.name()
                        )));
                    }
                    if mode > self.max_mode {
                        return Err(bad(format!(
                            "`{tool}` needs mode \"{}\" but the invoker cap (--max-mode) is \"{}\"",
                            mode.name(),
                            self.max_mode.name()
                        )));
                    }
                    let (resolved, _) = resolve(args, env).map_err(bad)?;
                    if let Some(n) = protected_setting(tool, &resolved) {
                        return Err(bad(format!("a script may not change `{n}` (the user's Settings toggle is the only lever)")));
                    }
                    check_schema(def, args).map_err(bad)?;
                    for c in expect {
                        resolve(&c.operand, env).map_err(bad)?;
                    }
                    self.steps.push(PlanStep {
                        seq: self.steps.len() + 1,
                        line: l.no,
                        tool: tool.clone(),
                        args: resolved,
                        mode,
                        idempotent: def.idempotent,
                        poll: is_poll,
                        each: self.each.clone(),
                    });
                    if let Some(c) = capture {
                        env.set_pending(c);
                    }
                }
                Step::Set { name, value } | Step::Bind { name, value } => {
                    let (v, pending) = resolve(value, env).map_err(bad)?;
                    if pending {
                        env.set_pending(name);
                    } else {
                        env.set(name, v);
                    }
                }
                Step::Each { var, list, max, body } => {
                    let (resolved, pending) = resolve(list, env).map_err(bad)?;
                    if !pending {
                        // A header var or `set` literal: the plan is exact.
                        for v in loop_items(list, &resolved, *max).map_err(bad)? {
                            env.set(var, v.clone());
                            self.walk(body, env)?;
                        }
                        continue;
                    }
                    // Walked ONCE for up to `max` iterations, so a name the body
                    // assigns is unknown on entry (iteration 2 sees what 1 left).
                    let mut names = BTreeSet::from([var.as_str()]);
                    assigned(body, &mut names);
                    let known: Vec<&str> = names.iter().copied().filter(|n| env.knows(n)).collect();
                    for n in &known {
                        env.set_pending(n);
                    }
                    env.set_pending(var);
                    self.each.push(PlanLoop { var: var.clone(), list: resolved, max: *max });
                    self.walk(body, env)?;
                    self.each.pop();
                    // The list may be empty: a name only the body assigns does not
                    // exist afterwards, so using it there is a validation error.
                    for n in names {
                        env.forget(n);
                    }
                    for n in known {
                        env.set_pending(n);
                    }
                }
                Step::Assert { conds } => {
                    for c in conds {
                        if let Subject::Ref(r) = &c.subject {
                            subject_ref(r, env).map_err(bad)?;
                        }
                        resolve(&c.operand, env).map_err(bad)?;
                    }
                }
            }
        }
        Ok(())
    }
}

/// Every name `lines` can assign: captures, `set`, loop variables.
fn assigned<'a>(lines: &'a [Line], out: &mut BTreeSet<&'a str>) {
    for l in lines {
        match &l.step {
            Step::Call { capture, .. } | Step::Poll { capture, .. } => out.extend(capture.as_deref()),
            Step::Set { name, .. } | Step::Bind { name, .. } => {
                out.insert(name);
            }
            Step::Each { var, body, .. } => {
                out.insert(var);
                assigned(body, out);
            }
            Step::Assert { .. } => {}
        }
    }
}

/// The items of a resolved loop list. Too long is refused whole, never cut
/// short: a silent partial pass over the tracks would look like success.
fn loop_items<'a>(list: &Value, resolved: &'a Value, max: usize) -> Result<&'a [Value], String> {
    let name = list.as_str().unwrap_or_default();
    let Value::Array(items) = resolved else {
        return Err(format!("`for` over `{name}` needs a list, got {}", json_kind(resolved)));
    };
    if items.len() > max {
        return Err(format!("`for` over `{name}` has {} items, more than its max={max}", items.len()));
    }
    Ok(items)
}

fn json_kind(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "a boolean",
        Value::Number(_) => "a number",
        Value::String(_) => "a string",
        Value::Array(_) => "a list",
        Value::Object(_) => "an object",
    }
}

/// An assert subject must be exactly one `$name.path` reference; checks
/// the root is known and returns it with its path.
fn subject_ref(r: &str, env: &Env) -> Result<(String, Vec<String>), String> {
    match tokenize(r)?.as_slice() {
        [Tok::Ref { name, path, braced: false }] => {
            if !env.knows(name) {
                return Err(format!("unknown variable `${name}`"));
            }
            Ok((name.clone(), path.clone()))
        }
        _ => Err(format!("assert \"ref\" must be a bare `$name.path` reference, got {r:?}")),
    }
}

// ── transport + interpreter ─────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq)]
pub enum TransportError {
    /// No usable live instance (→ exit 3).
    NoInstance(String),
    /// Anything else on the wire (→ exit 5).
    Failed(String),
}

/// One JSON-RPC request in, one response out (S4 seam). The script layer
/// never touches `App` directly.
pub trait Transport {
    fn send(&mut self, req: &Value) -> Result<Value, TransportError>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogMode {
    /// Every record, with results (default).
    Full,
    /// The pure call stream: no `result`, no `error.message`.
    Calls,
    /// Only the final `done` line.
    None,
}

/// What a run produced. `render` yields the canonical stdout log.
#[derive(Clone, Debug)]
pub struct Report {
    header: Value,
    records: Vec<Value>,
    pub exit: ExitCode,
    pub error: Option<ScriptError>,
    /// Steps executed (calls + polls + sets + asserts; loop binds are free).
    pub steps: usize,
    /// `(source line, attempts used)` per poll — TIMING data, so it is
    /// stderr-only and NEVER part of [`Report::render`] (design §5 rule 3).
    pub poll_attempts: Vec<(usize, u64)>,
}

impl Report {
    fn done(&self) -> Value {
        json!({"done": true, "exit": self.exit.code(), "steps": self.steps})
    }

    /// Canonical JSONL log (compact, keys sorted, `\n`-terminated lines).
    /// The token is never part of it (the script layer never sees it).
    pub fn render(&self, mode: LogMode) -> String {
        let mut out = Vec::new();
        if mode != LogMode::None {
            out.push(self.header.clone());
            for r in &self.records {
                match mode {
                    LogMode::Full => out.push(r.clone()),
                    LogMode::Calls => {
                        if r.get("call").is_some() {
                            let mut r = r.clone();
                            if let Some(o) = r.as_object_mut() {
                                o.remove("result");
                                if let Some(e) = o.get_mut("error").and_then(|e| e.as_object_mut()) {
                                    e.remove("message");
                                }
                            }
                            out.push(r);
                        }
                    }
                    LogMode::None => {}
                }
            }
        }
        out.push(self.done());
        out.iter().map(|v| v.to_string() + "\n").collect()
    }

    /// The ordered `(line, tool)` list of calls that were executed.
    pub fn calls(&self) -> Vec<(usize, String)> {
        self.records
            .iter()
            .filter_map(|r| Some((r.get("line")?.as_u64()? as usize, r.get("call")?.as_str()?.to_string())))
            .collect()
    }
}

fn num(v: &Value) -> Option<f64> {
    v.as_f64()
}

fn values_eq(a: &Value, b: &Value) -> bool {
    a == b || matches!((num(a), num(b)), (Some(x), Some(y)) if x == y)
}

fn get_path<'a>(v: &'a Value, path: &str) -> Option<&'a Value> {
    let mut cur = v;
    for seg in path.split('.').filter(|s| !s.is_empty()) {
        cur = step_into(cur, seg)?;
    }
    Some(cur)
}

fn eval_cond(label: &str, actual: Option<&Value>, op: Op, operand: &Value) -> Result<(), String> {
    let opname = OPS.iter().find(|(_, o)| *o == op).map(|(n, _)| *n).unwrap_or("?");
    if op == Op::Exists {
        let want = operand.as_bool().unwrap_or(true);
        return if actual.is_some() == want {
            Ok(())
        } else {
            Err(format!("{label}: expected exists={want}, but it is {}", if actual.is_some() { "present" } else { "absent" }))
        };
    }
    let Some(a) = actual else {
        return Err(format!("{label}: expected {opname} {operand}, but the value is absent"));
    };
    let ok = match op {
        Op::Eq => values_eq(a, operand),
        Op::Ne => !values_eq(a, operand),
        _ => match (num(a), num(operand)) {
            (Some(x), Some(y)) => match op {
                Op::Gt => x > y,
                Op::Gte => x >= y,
                Op::Lt => x < y,
                _ => x <= y,
            },
            _ => return Err(format!("{label}: `{opname}` needs numbers, got {a} vs {operand}")),
        },
    };
    if ok {
        Ok(())
    } else {
        Err(format!("{label}: expected {opname} {operand}, got {a}"))
    }
}

/// Map a failed JSON-RPC / tool response to (exit, error record).
fn classify(resp: &Value) -> Result<Value, (ExitCode, Value)> {
    if let Some(e) = resp.get("error") {
        let code = e.get("code").and_then(|c| c.as_i64()).unwrap_or(0);
        let message = e.get("message").and_then(|m| m.as_str()).unwrap_or("").to_string();
        let exit = match code {
            -32003 => ExitCode::Latched,
            -32601 | -32602 => ExitCode::CallFailed,
            _ => ExitCode::Transport,
        };
        return Err((exit, json!({"kind": "jsonrpc", "code": code, "message": message})));
    }
    let Some(r) = resp.get("result") else {
        return Err((ExitCode::Transport, json!({"kind": "malformed", "message": "reply has neither result nor error"})));
    };
    if r.get("isError").and_then(|b| b.as_bool()) == Some(true) {
        let kind = r["structuredContent"]["error"].as_str().unwrap_or("error").to_string();
        let message = r["content"][0]["text"].as_str().unwrap_or("").to_string();
        return Err((ExitCode::CallFailed, json!({"kind": kind, "message": message})));
    }
    match r.get("structuredContent") {
        Some(s) => Ok(s.clone()),
        None => Err((ExitCode::Transport, json!({"kind": "malformed", "message": "result has no structuredContent"}))),
    }
}

/// The runner's ONLY use of the clock (pacing between poll attempts; design
/// §4). Injected so the interpreter stays clock-free: `script_cli`
/// supplies a real sleeper, tests a recording one, and [`run`] a [`NoSleep`].
pub(crate) trait Sleeper {
    fn sleep_ms(&mut self, ms: u64);
}

/// Does not wait: attempts follow each other immediately (headless pins,
/// the in-process transport where nothing can change between attempts).
struct NoSleep;

impl Sleeper for NoSleep {
    fn sleep_ms(&mut self, _ms: u64) {}
}

/// Where the interpreter is: one entry per open [`Step::Each`], innermost
/// last, above the script's own steps.
enum Work<'a> {
    Lines(std::slice::Iter<'a, Line>),
    Loop { var: &'a str, items: std::vec::IntoIter<Value>, body: &'a [Line] },
}

/// The next step to execute, binding loop variables on the way.
fn next_line<'a>(work: &mut Vec<Work<'a>>, env: &mut Env) -> Option<&'a Line> {
    loop {
        let body = match work.last_mut()? {
            Work::Lines(it) => match it.next() {
                Some(l) => return Some(l),
                None => None,
            },
            // The item goes in as is: text from a live result is data, a
            // `$` in it is never substituted again.
            Work::Loop { var, items, body } => items.next().map(|v| {
                env.set(var, v);
                *body
            }),
        };
        match body {
            Some(b) => work.push(Work::Lines(b.iter())),
            None => {
                work.pop();
            }
        }
    }
}

/// Validate, then execute `script` strictly in order through `transport`.
/// Stops at the first failure (unless the call is `optional` and merely
/// failed). Never panics on script content. Polls do not wait
/// ([`NoSleep`]); use [`run_with_sleeper`] to pace them.
pub fn run(
    script: &Script,
    tools: &[ToolDef],
    overrides: &BTreeMap<String, Value>,
    max_mode: Mode,
    transport: &mut dyn Transport,
) -> Report {
    run_with_sleeper(script, tools, overrides, max_mode, transport, &mut NoSleep)
}

/// [`run`] with an injected [`Sleeper`] for `poll` pacing.
pub(crate) fn run_with_sleeper(
    script: &Script,
    tools: &[ToolDef],
    overrides: &BTreeMap<String, Value>,
    max_mode: Mode,
    transport: &mut dyn Transport,
    sleeper: &mut dyn Sleeper,
) -> Report {
    let mut report = Report {
        header: json!({"slscript": 1, "name": script.header.name, "vars": script.header.vars}),
        records: Vec::new(),
        exit: ExitCode::Ok,
        error: None,
        steps: 0,
        poll_attempts: Vec::new(),
    };
    // Validate everything BEFORE the first call.
    if let Err(e) = plan(script, tools, overrides, max_mode) {
        report.exit = e.exit;
        report.error = Some(e);
        return report;
    }
    let vars = effective_vars(script, overrides).expect("validated by plan");
    report.header = json!({"slscript": 1, "name": script.header.name, "vars": vars});
    let mut env = Env { vals: vars, runtime: BTreeSet::new() };
    let mut id = 0u64;
    let mut seq = 0usize;

    macro_rules! fail {
        ($line:expr, $exit:expr, $msg:expr) => {{
            let msg: String = $msg;
            report.exit = $exit;
            report.error = Some(ScriptError::new($line, $exit, msg));
            report.steps = seq;
            return report;
        }};
    }

    let mut work = vec![Work::Lines(script.steps.iter())];
    while let Some(l) = next_line(&mut work, &mut env) {
        if !matches!(l.step, Step::Bind { .. } | Step::Each { .. }) {
            seq += 1;
        }
        match &l.step {
            // A loop variable binding: silent (no record, no seq).
            Step::Bind { name, value } => match resolve(value, &env) {
                Ok((v, _)) => {
                    env.vals.insert(name.clone(), v);
                }
                Err(m) => fail!(l.no, ExitCode::Expect, m),
            },
            // Silent like a bind: the log shows what the iterations did.
            Step::Each { var, list, max, body } => {
                let items = resolve(list, &env).and_then(|(v, _)| loop_items(list, &v, *max).map(<[Value]>::to_vec));
                match items {
                    Ok(items) => work.push(Work::Loop { var, items: items.into_iter(), body }),
                    Err(m) => fail!(l.no, ExitCode::Expect, m),
                }
            }
            Step::Poll { tool, args, until, every_ms, max, capture } => {
                let args = match resolve(args, &env) {
                    Ok((a, _)) => a,
                    Err(m) => fail!(l.no, ExitCode::Expect, m),
                };
                // ONE logical step = ONE request id: the attempt count can
                // never shift the ids (or bytes) of any later request.
                id += 1;
                let req = json!({
                    "jsonrpc": "2.0", "id": id, "method": "tools/call",
                    "params": {"name": tool, "arguments": args},
                });
                let mut rec = json!({"seq": seq, "line": l.no, "call": tool, "args": args, "poll": true});
                let mut attempts = 0u64;
                loop {
                    attempts += 1;
                    let outcome = match transport.send(&req) {
                        Ok(resp) => classify(&resp),
                        Err(TransportError::NoInstance(m)) => {
                            Err((ExitCode::NoInstance, json!({"kind": "no_instance", "message": m})))
                        }
                        Err(TransportError::Failed(m)) => Err((ExitCode::Transport, json!({"kind": "transport", "message": m}))),
                    };
                    let result = match outcome {
                        Ok(r) => r,
                        Err((exit, err)) => {
                            let msg = format!(
                                "{tool}: {}{}",
                                err["kind"].as_str().unwrap_or("error"),
                                err["message"].as_str().filter(|m| !m.is_empty()).map(|m| format!(" — {m}")).unwrap_or_default()
                            );
                            rec["ok"] = json!(false);
                            rec["error"] = err;
                            report.records.push(rec);
                            report.poll_attempts.push((l.no, attempts));
                            fail!(l.no, exit, msg);
                        }
                    };
                    let mut miss: Option<String> = None;
                    for c in until {
                        let Subject::Path(p) = &c.subject else { continue };
                        let r = resolve(&c.operand, &env).and_then(|(operand, _)| {
                            eval_cond(&format!("poll `{p}` of {tool}"), get_path(&result, p), c.op, &operand)
                        });
                        if let Err(m) = r {
                            miss = Some(m);
                            break;
                        }
                    }
                    match miss {
                        None => {
                            rec["ok"] = json!(true);
                            rec["result"] = result.clone();
                            if let Some(c) = capture {
                                env.vals.insert(c.clone(), result);
                            }
                            report.records.push(rec);
                            report.poll_attempts.push((l.no, attempts));
                            break;
                        }
                        Some(m) if attempts >= *max => {
                            rec["ok"] = json!(false);
                            // The attempt count is timing: never in the log.
                            rec["error"] = json!({"kind": "poll_exhausted", "message": format!("{tool}: condition never held within max={max}: {m}")});
                            report.records.push(rec);
                            report.poll_attempts.push((l.no, attempts));
                            fail!(l.no, ExitCode::Expect, format!("poll {tool}: condition never held within max={max} attempts ({m})"));
                        }
                        Some(_) => sleeper.sleep_ms(*every_ms),
                    }
                }
            }
            Step::Set { name, value } => match resolve(value, &env) {
                Ok((v, _)) => {
                    report.records.push(json!({"seq": seq, "line": l.no, "set": name, "value": v}));
                    env.vals.insert(name.clone(), v);
                }
                Err(m) => fail!(l.no, ExitCode::Expect, m),
            },
            Step::Assert { conds } => {
                for c in conds {
                    let Subject::Ref(r) = &c.subject else { continue };
                    let verdict = (|| -> Result<(), String> {
                        let (name, path) = subject_ref(r, &env)?;
                        let actual = match lookup(&env, &name, &path)? {
                            Look::Found(v) => Some(v),
                            _ => None,
                        };
                        let (operand, _) = resolve(&c.operand, &env)?;
                        eval_cond(&format!("assert {r}"), actual.as_ref(), c.op, &operand)
                    })();
                    if let Err(m) = verdict {
                        report.records.push(json!({
                            "seq": seq, "line": l.no, "assert": false,
                            "error": {"kind": "assert", "message": m},
                        }));
                        fail!(l.no, ExitCode::Expect, m);
                    }
                }
                report.records.push(json!({"seq": seq, "line": l.no, "assert": true}));
            }
            Step::Call { tool, args, capture, expect, optional } => {
                let args = match resolve(args, &env) {
                    Ok((a, _)) => a,
                    Err(m) => fail!(l.no, ExitCode::Expect, m),
                };
                // Run-time twin of the static self-protection (a `$ref`
                // can name the setting only now).
                if let Some(n) = protected_setting(tool, &args) {
                    fail!(l.no, ExitCode::Invalid, format!("a script may not change `{n}`"));
                }
                id += 1;
                let req = json!({
                    "jsonrpc": "2.0", "id": id, "method": "tools/call",
                    "params": {"name": tool, "arguments": args},
                });
                let mut rec = json!({"seq": seq, "line": l.no, "call": tool, "args": args});
                let outcome = match transport.send(&req) {
                    Ok(resp) => classify(&resp),
                    Err(TransportError::NoInstance(m)) => {
                        Err((ExitCode::NoInstance, json!({"kind": "no_instance", "message": m})))
                    }
                    Err(TransportError::Failed(m)) => Err((ExitCode::Transport, json!({"kind": "transport", "message": m}))),
                };
                match outcome {
                    Ok(result) => {
                        rec["ok"] = json!(true);
                        rec["result"] = result.clone();
                        // expect: assertions on the result.
                        let mut failed: Option<String> = None;
                        for c in expect {
                            let Subject::Path(p) = &c.subject else { continue };
                            let r = resolve(&c.operand, &env).and_then(|(operand, _)| {
                                eval_cond(&format!("expect `{p}` of {tool}"), get_path(&result, p), c.op, &operand)
                            });
                            if let Err(m) = r {
                                failed = Some(m);
                                break;
                            }
                        }
                        if let Some(m) = failed {
                            rec["ok"] = json!(false);
                            rec.as_object_mut().map(|o| o.remove("result"));
                            rec["error"] = json!({"kind": "expect", "message": m});
                            report.records.push(rec);
                            fail!(l.no, ExitCode::Expect, m);
                        }
                        if let Some(c) = capture {
                            env.vals.insert(c.clone(), result);
                        }
                        report.records.push(rec);
                    }
                    Err((exit, err)) => {
                        let msg = format!(
                            "{tool}: {}{}",
                            err["kind"].as_str().unwrap_or("error"),
                            err["message"].as_str().filter(|m| !m.is_empty()).map(|m| format!(" — {m}")).unwrap_or_default()
                        );
                        rec["ok"] = json!(false);
                        rec["error"] = err;
                        report.records.push(rec);
                        if *optional && exit == ExitCode::CallFailed {
                            continue; // a tolerated domain failure
                        }
                        fail!(l.no, exit, msg);
                    }
                }
            }
        }
    }
    report.steps = seq;
    report
}

// Pins live in `src/mcp/script/tests.rs`, declared from `ui.rs` (they seed
// private App fields): `v405_script_pins`.
