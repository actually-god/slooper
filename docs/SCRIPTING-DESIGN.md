# slooper project-automation scripts — design (SCRIPT series spine)

> **Now shipped.** `slooper --run-script` runs these scripts ([SCRIPTING.md](SCRIPTING.md)). The text below is the design record.

Status: **design authority for the SCRIPT series** (card t_154ad410, 2026-12-14).
No product code ships with this document. Cards of the series
(`script-runner-a/b/c`, `script-docs-*`, `script-examples`) implement and
document exactly what is decided here; a card that needs to deviate edits this
file in its own PR first.

**What the user asked (2026-12-14, exact words):** *"Add (or ensure) there is
good support for scripting; essentially automating things the MCP can access,
but with deterministic scripts (similar to reaper scripts). Ensure good
documentation is available for humans or agents to build and use those
scripts."*

**Reading check.** "Scripting" here = automation scripts that drive the SAME
surface the MCP exposes (`docs/MCP.md`: 68 tools — `src/mcp/`, the `mcp_*`
dispatchers under `src/ui/`). It is NOT the effect/synth rust-script plugin
system (`src/synth.rs`, `src/scriptbuild.rs`, `effects/`). Deterministic =
same script + same project ⇒ same result and the same ordered MCP calls; no
wall-clock, no RNG, no environment lookups unless the script is handed them
explicitly.

## Decision list

| # | Decision | Chosen | Rejected |
| --- | --- | --- | --- |
| S1 | Mechanism | **`slooper --run-script <file>`**: a GUI-less client mode of the existing binary (sibling of `--mcp-bridge`) that executes a *data* file of MCP calls against the live instance over the loopback endpoint, and exits with a meaningful code | (b) docs + curl/Python recipes only; (c) an embedded interpreter |
| S2 | Script format | **`.slscript` = JSON Lines**: one JSON object per line, blank lines and full-line `#` comments allowed, a mandatory header line, plain `serde_json` | TOML/YAML (new deps); one big JSON document (no line numbers for "failing line"); a custom text DSL (a second parser to keep deterministic) |
| S3 | Language power | **Data, not code**: `call` / `poll` / `set` / `assert` / bounded `for…end` / `$ref` substitution. Not Turing-complete: no `while`, no recursion, no eval | rhai / mlua / boa / wasm / Python embedding (new dependency AND arbitrary code execution — **operator decision**, see §9) |
| S4 | Seam | The interpreter is generic over a `Transport`; two implementations: **in-process** (`rpc::dispatch(&req, &mut App)` — what the app's own action (§11) and the pins use) and **HTTP** (`bridge::forward` — the CLI). The script layer never touches `App` directly | any path that pokes state around the MCP dispatcher |
| S5 | New dependencies | **None** (std + serde_json, as MCP-DESIGN D1) | — |
| S6 | Headless engine | **Out of scope.** All project state lives in `App` on the UI thread; a script needs a running instance with MCP ticked on (§2 G14) | a GUI-less "slooper-engine" mode (a second DAW — the NO_START/one-instance doctrine forbids it) |

Interaction designs sketched before choosing (one line each, the rejected
two are the right-hand column above): *(a)* **`--run-script file.slscript`,
exit code + JSONL result log** — user types one command, CI/agents read
`$?` and stdout; *(b)* **client library + recipes** — every script author
re-implements token discovery, retry, polling and exit semantics, and no
validation can happen before the first mutation; *(c)* **embedded language**
— most expressive, but a dependency + code-exec decision that belongs to the
operator, not to a design card. (a) is the simplest thing that fully serves
"run a file, get results, exit code, no LLM", and it leaves (c) open as a
later pure-add (any `.slscript` generator, in any language, already works
through `--run-script -`).

## 1. Audit — what exists (all anchors grep-verified against `origin/staging` bd72859)

* `slooper --mcp-bridge` (`src/main.rs:49`, `std::env::args().any(|a| a == "--mcp-bridge")`)
  is handled BEFORE any GUI/JACK init and calls `slooper::mcp::bridge::run()`.
  It reads newline-delimited JSON-RPC from stdin, forwards **each line as one
  `POST /mcp`** to the live instance (`bridge::forward`, 10 s read timeout),
  prints each response line on stdout, **writes nothing for 202**, logs to
  stderr and exits on stdin EOF. Exit 0 whatever happened (only a stdout write
  failure → 2): a missing endpoint file prints a hint and *drops the line*;
  a failed forward prints `forward failed` and *drops the line*.
* The server (`src/mcp/mod.rs`): loopback only, accept loop, ≤ 8 live
  connections, bounded `sync_channel::<Cmd>(16)`, `App::logic` drains ≤ 16 per
  frame and runs `rpc::dispatch` **on the UI thread**; worker waits 5 s
  (`Duration::from_secs(5)`) → `-32002`; full queue → `-32001`; caught panic →
  `-32000`; read-only latch → `-32003`.
* Discovery: `<data_dir>/mcp-endpoint.json` `{port, token, pid, version, name}`
  (`bridge::endpoint_path` / `read_endpoint`, 0600, atomic tmp+rename,
  `SLOOPER_DATA_DIR` overrides; "last-started instance wins",
  `docs/MCP-DESIGN.md` §11.2). The bridge re-reads it per line.
* The registry (`src/mcp/tools.rs`: `ToolDef { name, schema, read,
  destructive, idempotent, execute }`, `tools::table()`, dumped by
  `examples/mcp_tool_dump.rs`): 68 tools = 28 read + 40 write, of which 9
  destructive (`chain.remove assets.remove sampler.layers.remove
  midi.note.remove project.save project.load clips.delete bindings.remove
  instrument.unbind`). Read/write is a declared flag, never a name heuristic.
* Result shape (`rpc.rs`): success = `result.structuredContent` (observed-then-ack);
  domain failure = a SUCCESSFUL JSON-RPC result with `isError:true` and
  `structuredContent.error ∈ ERROR_KINDS` (`invalid_params not_found
  out_of_range wrong_kind read_only busy`); protocol failure = JSON-RPC `error`.
* In-process driving exists only as a test seam: `src/mcp/testkit.rs`
  (`call`, `structured`, `is_error`) over `rpc::dispatch` on a `headless_app`.
* Settings the script layer must respect: `Config.mcp_enabled`, `mcp_port`,
  `mcp_read_only` (`src/config.rs`; all three live-tier in `src/mcp_settings/mod.rs`).

### Gap table vs a Reaper-style script run

<!-- gaps:begin -->
| id | gap | verdict | evidence / note |
| --- | --- | --- | --- |
| G1 | Run a file non-interactively | partial | exists: `slooper --mcp-bridge < lines.jsonl` replays raw JSON-RPC lines; missing: a first-class `--run-script <file>` (no handshake/`tools/call` envelope boilerplate, no argv file) |
| G2 | Per-call results as a machine-readable log | partial | exists: bridge prints raw response lines; missing: step numbering, source line, ok/error normalisation, a stable canonical log |
| G3 | Process exit code reflects success/failure | missing | bridge exits 0 even when every call failed or the endpoint is absent |
| G4 | Stop at first failing call, name the failing line | missing | bridge forwards the next line regardless |
| G5 | Use an earlier result in a later call (`assets.list` id → `assets.assign`) | missing | no capture / variable layer anywhere |
| G6 | Loops / ranges ("set vol on tracks 0..16") | missing | — |
| G7 | Wait for async completion (`chain.pick` loading, `export.render`, plugin scan, `project.load` plugin chains) | missing | tools document "poll until …" but no script can; sleeping is non-deterministic unless bounded and not logged |
| G8 | Validate / dry-run before touching the project | missing | the binary carries `tools::table()` (names, schemas, read/destructive/idempotent) so offline validation is possible; nothing uses it |
| G9 | Determinism guarantee | partial | exists: dispatcher is deterministic, `serde_json` object keys serialize sorted (no `preserve_order` in the tree); missing: sequential ids, canonical call log, no clock/RNG surface, volatile-tool marking |
| G10 | Read-only latch + destructive flag | exists | app-side latch `-32003` (`rpc::tools_call`) and `destructiveHint`; missing script-level declared scope (G11) |
| G11 | Script-level permission scope (a script states it only reads / writes / destroys) | missing | — |
| G12 | Endpoint discovery without the GUI | exists | `bridge::read_endpoint`, `endpoint_path`, `paths::data_dir` |
| G13 | Windows console + exit code | missing | `#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]` (`src/main.rs:17`): a console launch gets no stdout and `cmd`/PowerShell do not wait for or report the exit code of a GUI-subsystem exe; no `AttachConsole` anywhere in `src/` |
| G14 | Run with no GUI instance (headless engine) | missing, by decision | state lives in `App` on the UI thread (`McpServer::drain`); S6 declines it |
| G15 | In-process script test harness | exists | `src/mcp/testkit.rs` — becomes the runner's in-process `Transport` fixture |
| G16 | Retry safety classification | partial | exists: `idempotentHint` per tool, `-32001` = not executed (retry-safe); missing: the rule that `-32002` MUST NOT be retried — the call is still queued and executes later (§4) |
| G17 | Documentation: tool reference | exists | `docs/MCP.md` (pin `mcp_docs_cover_live_tool_table`) |
| G18 | Documentation: how to write/run a script (human + agent) | missing | cards `script-docs-human`, `script-docs-agent`, `script-examples` |
<!-- gaps:end -->

### Anchor table (every file path / symbol this design leans on)

The pin `v400_scripting_design_anchors_exist` reads this table and fails if a
needle disappears from its file (so the design cannot silently rot).

<!-- anchors:begin -->
| file | needle | why |
| --- | --- | --- |
| `src/main.rs` | `a == "--mcp-bridge"` | CLI-mode dispatch point the runner mirrors (before GUI init) |
| `src/main.rs` | `windows_subsystem = "windows"` | G13 Windows console trap |
| `src/mcp/bridge.rs` | `pub fn run()` | the stdin replay loop (G1, exit 0 behavior) |
| `src/mcp/bridge.rs` | `pub fn read_endpoint` | discovery (G12) |
| `src/mcp/bridge.rs` | `fn forward(` | one POST per line — HTTP transport base |
| `src/mcp/http.rs` | `pub const MAX_BODY` | request size cap the runner must respect |
| `src/mcp/http.rs` | `pub fn gate(` | the fixed 405→403→403→401→404 order |
| `src/mcp/rpc.rs` | `pub fn dispatch(` | the in-process transport seam (S4) |
| `src/mcp/rpc.rs` | `-32003` | read-only latch refusal |
| `src/mcp/rpc.rs` | `pub const ERROR_KINDS` | domain error taxonomy |
| `src/mcp/tools.rs` | `pub struct ToolDef` | validation source: name/schema/read/destructive/idempotent |
| `src/mcp/tools.rs` | `pub fn table()` | offline registry for validate + dry-run (G8) |
| `src/mcp/mod.rs` | `pub fn drain(` | UI-thread execution (determinism + G14) |
| `src/mcp/mod.rs` | `Duration::from_secs(5)` | the 5 s UI wait → `-32002` (G16) |
| `src/mcp/mod.rs` | `sync_channel::<Cmd>(16)` | queue bound → `-32001` |
| `src/mcp/testkit.rs` | `pub(crate) fn call(` | in-process harness (G15) |
| `src/config.rs` | `pub mcp_read_only` | the latch |
| `src/mcp_settings/mod.rs` | `"mcp_read_only"` | settings surface the runner must not let a script flip |
| `src/paths.rs` | `pub fn data_dir` | endpoint file home (`SLOOPER_DATA_DIR`) |
| `examples/mcp_tool_dump.rs` | `tools::table()` | registry dump the docs derive from |
| `docs/MCP.md` | `## Tool reference` | the tool reference scripts target (68 tools at design time; the count is NOT pinned here) |
| `docs/MCP-DESIGN.md` | `Multi-instance` | "last-started endpoint wins" (§11.2) |
<!-- anchors:end -->

## 2. The mechanism: `slooper --run-script`

```
slooper --run-script <file|->  [--dry-run [--live]]
                               [--var name=value]…      explicit inputs (§5)
                               [--max-mode read|write|destructive]
                               [--log full|calls|none]  stdout log shape (§6)
                               [--out <file>]           also write the log + final line here
                               [--endpoint <file>]      override <data_dir>/mcp-endpoint.json
```

Handled in `main()` next to `--mcp-bridge`, **before** GUI/JACK/config init —
this process is a pipe client, never a second DAW. Implementation home:
`src/mcp/script.rs` (parser, validator, interpreter, `Transport` trait,
in-process transport) + a 40-line CLI shim. HTTP transport reuses
`bridge::read_endpoint` / `forward` (made `pub(crate)`; the 202-means-notification
case is impossible for `tools/call` requests with an `id`).

`-` reads the script from stdin: an agent or a Python/shell generator pipes
generated script text straight in, so "write the script in your favourite
language" works without any embedded interpreter.

## 3. Script format (`.slscript`, v1)

* UTF-8, `\n` or `\r\n` (Windows editors), one JSON object per line.
  Blank lines and lines whose first non-blank char is `#` are ignored (they
  still count for line numbers).
* The **first** non-comment line is the header:
  `{"slscript":1,"mode":"write","name":"vocal-bus-setup","vars":{"track":2}}`
  — `mode` is required (`read`|`write`|`destructive`, §7), `vars` are
  defaults a `--var` can override, `name` is a label for the log.
* Steps (each line one of):

| step | shape | meaning |
| --- | --- | --- |
| call | `{"call":"mixer.set","args":{"track":"$track","control":"vol","value":96},"as":"m","expect":[{"path":"value","eq":96}],"optional":false}` | one `tools/call`; `as` captures `structuredContent`; `expect` asserts on the result (`path` dotted, numeric segments index arrays; ops `eq ne gt gte lt lte exists`) |
| poll | `{"poll":"export.status","args":{},"until":[{"path":"state","eq":"done"}],"every_ms":250,"max":240,"as":"st"}` | repeat a **read** tool until `until` holds, ≤ `max` attempts, fixed `every_ms`; exhausting `max` is a step failure |
| set | `{"set":"n","value":"$a.count"}` | bind a variable from a literal or a capture |
| assert | `{"assert":[{"ref":"$st.ok","eq":true}]}` | assert on captured/variable values without a call |
| for / end | `{"for":"i","range":[0,16]}` … `{"end":true}` (also `"in":[…]`) | bounded loop, ≤ 4096 iterations, nesting ≤ 4, whole script ≤ 10 000 expanded steps; `i` is a variable inside |
| for over a result | `{"for":"t","in":"$m.tracks","max":64}` … `{"end":true}` | the same loop over a list an earlier call returned (v3120, §3.1) |
| note | `{"note":"free text"}` | stderr trace only; never in the stdout log |

* **Substitution** (the only "expression" language): a JSON string that is
  *entirely* `"$name"` or `"$name.dotted.path"` is replaced by the typed value
  (number stays number); `"…${name}…"` text-interpolates a scalar into a longer
  string; `"$$"` is a literal `$`. An unresolved reference is a *validation*
  error where statically knowable (unknown variable) and a runtime step
  failure otherwise (capture path absent).
* No includes, no env lookup, no clock, no RNG in v1. A path that differs per
  machine (sample folders) is a `vars` default overridden with `--var`, and the
  `--var` values are echoed in the log header — the run is reproducible from
  (script, vars, project).

### 3.1 Loops over a result (v3120)

`in` may be exactly one `"$name"` / `"$name.path"` reference to a list, so a
script can act once per track, clip or asset the project really has:

```
{"slscript":1,"mode":"write","name":"level-all"}
{"call":"mixer.list","as":"m"}
{"for":"t","in":"$m.tracks","max":64}
{"call":"mixer.set","args":{"track":"$t.track","control":"vol","value":100}}
{"end":true}
```

* **`max` is required** (1..=4096). The 10 000-step cap charges `max`
  iterations, nested loops multiply, and the check still runs before the
  first call.
* The list is read once, when the loop is reached, and walked in list order.
  A later change to the capture does not change the running loop.
* More than `max` items, or a value that is not a list, stops the script at
  the loop's line with exit 6 and runs no iteration. Nothing is cut short. An
  empty list runs nothing. If the list is known without a call (a header var
  or `--var`), a wrong list is a validation error instead (exit 2).
* Items are data: a `$` inside a track name is not substituted again.
* A name first assigned inside the loop is unknown after it, because the list
  may be empty.
* Permissions (§7) do not change. Mode, `--max-mode` and the tool table are
  checked on the body before the first call. The `mcp_*` settings check and
  the app's read-only latch apply to every iteration.
* `--dry-run` cannot know the list, so it prints each body call once with
  `"each":[{"for":"t","in":"<$m.tracks>","max":64}]` and adds `max_calls`, the
  most calls a run can make, to the closing line. A known list is planned
  item by item.
* The header stays `"slscript":1`. This form was refused before, and plans
  and logs of existing scripts are byte-identical.

## 4. Execution, errors, exit codes

Pipeline (all of validate runs **before the first call** — a typo never
leaves a half-applied project):

1. **Parse** every line (line number retained for every error).
2. **Validate**: header present; every `call`/`poll` tool exists in the table
   (`tools::table()`, or the instance's `tools/list` under `--dry-run --live`);
   args are checked against the declared `schema` (required keys present,
   JSON types, `enum`, `minimum`/`maximum`) after substitution where values are
   literal; `poll` targets are `read` tools; loops expand within the caps;
   mode check (§7); `settings.set` naming a `mcp_*` field is refused (§7).
3. **Execute** strictly in expanded order, one request in flight, ids `1..n`
   sequential.
4. **Stop at the first failure** unless the step is `"optional":true`.

Request ids are sequential per run; requests serialise through `serde_json`
whose object keys come out sorted (pinned by the runner card), so identical
(script, vars) produce **byte-identical request bytes**.

| exit | meaning | typical cause |
| --- | --- | --- |
| 0 | success | — |
| 1 | a call failed (`isError:true`, or JSON-RPC `-32601/-32602` at runtime) | `out_of_range`, `not_found`, `wrong_kind`, `busy` that persisted |
| 2 | script invalid / usage — **nothing was executed** | parse or validation error, bad `--var`, `--max-mode` exceeded |
| 3 | no usable live instance | endpoint file absent, connect refused, MCP not ticked on in Settings ▸ AUTOMATION |
| 4 | refused by the app's read-only latch (`-32003`) | user flipped the latch; untick it or run a `read` script |
| 5 | transport / UI-thread trouble: `-32002`, `-32000`, HTTP ≠ 200, `-32001` after retries, malformed reply | frozen frame loop, giant `project.load` |
| 6 | an `expect` / `assert` / `poll` condition failed, or a loop's result list was longer than `max` or not a list | state differs from what the script claimed |

First failure wins (the script stops, so there is exactly one code).
stderr always carries `error: <script>:<line>: <message>`; the stdout log
(§6) carries the same as a record.

**Retry rules (the safety-critical bit, from the dispatcher's own semantics).**
`-32001` (queue full) means *not executed* → the runner retries up to 5 times
with a fixed 200 ms gap (pacing, never logged or branched on). `-32002`
(UI-wait expired) means the command **is still queued and WILL run later**
(`McpServer::drain` discards only the *result*): the runner must NEVER retry it
and must stop with exit 5 — retrying a non-idempotent write would double-apply.
Pacing sleeps and poll intervals are the runner's only uses of the clock.

## 5. Determinism contract

1. Same script text + same `--var`s + same app state ⇒ **byte-identical
   request stream** (`--log calls` makes this checkable without any app).
2. No clock/RNG/env/filesystem is readable *by a script*; the language has
   no such primitive in v1. (A seeded `rand` could be added later only with an
   explicit `seed` header; it is not part of v1.)
3. A `poll` is **one logical step**: the log records the final response and
   `attempts` is stderr-only, so the *number* of polls (timing) cannot make two
   runs differ.
4. Results are as deterministic as the tool: write tools echo post-change
   state (observed-then-ack) and are deterministic; a few reads are
   **volatile by nature** (`backend.stats` xrun/DSP counters, `export.status`
   elapsed text, plugin-scan progress). The docs mark them; `--log calls`
   excludes results entirely so that tests assert the call stream, not the
   weather.
5. Loops over literal values expand statically in index order; `in` lists,
   literal or from a result, keep their order.
6. Failure is deterministic too: the failing step, its line, and the exit code
   are a pure function of (script, vars, app state).

## 6. The result log (stdout) and `--out`

JSON Lines, compact, keys sorted: a header `{"slscript":1,"name":…,"vars":{…}}`,
then one record per executed step —
`{"seq":3,"line":9,"call":"mixer.set","args":{…resolved…},"ok":true,"result":{…structuredContent…}}`
or `…"ok":false,"error":{"kind":"out_of_range","message":"…"}` — then
`{"done":true,"exit":0,"steps":5}`. `--log calls` drops `result`/`error.message`
(pure call stream); `--log none` prints only the final line. The token is
never written. `--out <file>` writes the same bytes to a file *and* the exit
code to `<file>.exit` — the Windows-safe channel (§8).

`--dry-run` prints the **plan**: the expanded call list (references that
depend on live results print as `<$name.path>`), per-step read/write/destructive
and idempotent flags, the highest mode required, and exits 0 (valid) or 2. It
needs no instance (offline table); `--dry-run --live` also fetches
`tools/list` from the instance (catching app/binary version skew) and reads
`settings.get mcp_read_only` (a read tool) to say *would be refused (exit 4)*.

## 7. Permission model (four independent layers)

1. **User opt-in + latch (existing, app-side, authoritative):** MCP is off
   until the user ticks it; `mcp_read_only` refuses every write tool with
   `-32003` at the next call → runner exit 4.
2. **Declared script scope:** the header's `mode` is enforced statically —
   `read` allows only `read` tools; `write` additionally allows non-destructive
   writes; `destructive` is required for any `destructive:true` tool
   (`project.load`, `clips.delete`, …). A step above the declared mode is a
   validation error (exit 2) before anything runs. The mode is one greppable
   line a human or agent reviews before running someone else's script.
3. **Caller cap:** `--max-mode` (default `write`) caps what the *invoker*
   accepts regardless of the header, so `--run-script untrusted.slscript`
   cannot silently run `destructive` steps without `--max-mode destructive`.
4. **Self-protection:** `settings.set` with `name` ∈ `mcp_enabled mcp_port
   mcp_read_only` is rejected at validation (a script must not saw off or
   unlock its own latch; the user's Settings toggle is the only lever).

There is deliberately no shell, file-write or process primitive in the language:
a script can only do what the MCP tools do, with the same trust as an agent
holding the token (same-user loopback secret, `docs/MCP-DESIGN.md` §3). Tools
that take paths (`project.load`, `assets.import`, `export.render`) keep their
own validation.

Concurrency: the human may keep using the GUI while a script runs; there is
no project lock and MCP writes bypass undo (`MCP-DESIGN` §11.1). Recommended
script shape for risky edits: a first step `project.save` under a scratch name.

## 8. Windows / parity (standing order: both OSes)

* Transport = `std::net` loopback + paths via `crate::paths` (chained
  single-component `.join()`), identical on both OSes.
* **G13:** the exe is GUI-subsystem. Piped/redirected stdout works (the
  bridge relies on it); an interactive console gets nothing, and shells do not
  wait for it. Runner-b therefore (a) calls `AttachConsole(ATTACH_PARENT_PROCESS)`
  when stdout is not redirected (needs the `windows` crate feature
  `Win32_System_Console` on the already-present dependency — a feature flag,
  not a new crate), (b) ships `--out` + `<file>.exit` as the reliable channel,
  and (c) documents `Start-Process -Wait -PassThru` for the exit code. A
  console-subsystem shim exe (`slooper-cli.exe`) would make `$?` work in
  PowerShell directly; that is a packaging change and is listed as an
  operator question (§9), not decided here.
* The slow-tier runner pin spawns the app's own binary as a child (W12e rule:
  `SLOOPER_PROBE_EXE`, never `SLOOPER_EXE_PATH`; bounded wait).

## 9. Open questions for the operator (non-blocking for the runner)

1. **Embedded language** (rhai / mlua / wasm): would give functions and string
   building. Loops over results no longer need one (v3120, §3.1). It is a new dependency and arbitrary code
   execution inside the app's trust domain; this design deliberately does not
   take it. If wanted, it is a separate decision card; `.slscript` stays the
   deterministic core either way.
2. **Console-subsystem `slooper-cli.exe`** on Windows (second `[[bin]]`, installer
   + release.yml change) vs the `AttachConsole`/`--out` approach above.
3. Seeded RNG primitive for generative scripts (humanize velocities) —
   v2, header `seed`, splitmix64 as `gen_token` already uses.

## 10. Series slicing (manifest confirmation)

The manifest has `script-design → script-runner → {script-docs-human,
script-docs-agent, script-examples}`. **Confirmed, with one amendment:** the
design above makes `script-runner` larger than one worker run (parser +
validator + interpreter + captures + CLI + HTTP transport + dry-run + Windows
console + loops + poll). Split it; every slice is one ask, one PR:

| key | lane | one ask | depends |
| --- | --- | --- | --- |
| `script-runner` (t_187e5ab5, narrowed) | feature-creator | `src/mcp/script.rs`: parse + validate + interpret `call`/`set`/`assert`/`expect`/`as` over the in-process `Transport`, canonical call log, exit-code enum, failing-line report, **dry-run planner**; pins: 5-call script through the real dispatcher (mixer set, clip move, automation add) asserts final state + ordered call log; determinism (two runs byte-identical call logs); failing call ⇒ non-zero + line | script-design |
| `script-cli` | feature-creator | `slooper --run-script`: `main.rs` shim, HTTP `Transport` (retry rules §4), `-`, `--var`, `--max-mode`, `--log`, `--out`/`.exit`, `--dry-run --live`, Windows `AttachConsole`; slow-tier socket+child pin | script-runner |
| `script-loops-poll` | feature-creator | `for…end` + `poll` + caps; pins incl. poll attempts not in the log | script-runner |
| `script-docs-human` (t_ecd09e87) | product-services | `docs/SCRIPTING.md` human guide | script-runner, script-cli, script-loops-poll |
| `script-docs-agent` (t_9ccb5ab4) | product-services | agent-facing authoring contract (schema, exit codes, determinism, a generation checklist) | script-runner, script-cli, script-loops-poll |
| `script-examples` (t_0079bf17) | plugin-designer | `examples/scripts/*.slscript` each run by a pin | script-runner, script-cli, script-loops-poll |

If `script-runner` still overruns a run, the doer moves the dry-run planner to
`script-cli` and says so in the card comment — nothing else moves.
Version claims: this design card claims **v400** (`v400_scripting_design_*`
pins); later cards take the next free vNN from git at dispatch.

## 11. Running a script inside the app (v3580)

The action *run script file* (a key or MIDI button, and a row in the command
palette) runs a `.slscript` file on the open project. It is a second front end
for the same runner, not a second runner.

1. Pick a file. The app makes the `--dry-run --live` checks. A script that
   fails them is refused with the message `--run-script` prints.
2. The app asks, naming the script, its calls and the highest mode they need.
   Below that it lists the plan, one row per planned call (v3610): line, mode,
   tool and arguments. A loop over a live result is one row with "up to N times".
   Nothing runs before **Run**, and there is no "never ask again".
3. `script_cli::execute` runs on its own thread. `App::script_frame` answers one
   call per frame on the UI thread, through `rpc::dispatch`. The audio thread is
   not involved, and a waiting `poll` holds no frame.
4. The status line says how it ended. An error, before or during the run, also
   opens a notice that stays until dismissed (v3610). The same action stops a running script:
   no further call runs, and the changes already made stay.

Of the layers in §7, the declared mode, the protected settings and the read-only
latch hold unchanged. The caller cap is the answer to the question: the run may
not go above the mode it named. MCP stays as it is, usually off, because no
socket is used. The text that was checked is the text that runs, even if the
file changes in between.

Opening a project never looks for scripts. Vars keep their defaults, as there is
no `--var` here.

### 11.1 Script actions (v3600)

`Config.script_actions` lists the scripts the user added: name, path and key.
Each is a palette row and a Settings row, and runs through steps 1 to 4 above,
so it is read, checked and asked about every time. The palette also adds and
removes them (v3610). Code: `src/ui/user_scripts.rs`.

* The list is not part of `MidiAction::ALL`. That table is fixed and positional;
  a script in it would need a migration for every file added or removed. For the
  key cells only, slot `N_ACTIONS + i` is script `i`.
* One key runs one thing. A cell refuses a key that is taken in either list. If
  an edited config still has it twice, the built-in action wins.
* The list is in `ProjSnap`, so adding, removing and binding can be undone.
* It is a restart-tier setting over MCP. Writing it lists a script; it does not
  run one.
