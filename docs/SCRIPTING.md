# Scripting slooper

A `.slscript` file is a list of MCP calls that `slooper --run-script` sends to
the running app, in order. The same tools the AI agent uses ([MCP.md](MCP.md))
are the only thing a script can do. Scripts are for repeatable setup and
checks: the same script on the same project makes the same calls in the same
order.

This is **not** the rust-script effect or synth system (`effects/`,
`synths/`). Those are plugin code. A `.slscript` is data.

Format, exit codes and the permission model are specified in
[SCRIPTING-DESIGN.md](SCRIPTING-DESIGN.md). This page is the how-to.

## Before you start

1. Get the app running with MCP turned on: Settings ▸ AUTOMATION ▸ MCP.
   Without it, `--run-script` exits 3.
2. Keep the read-only latch off if the script writes. With the latch on, the
   app refuses writes and the script exits 4.
3. Use the same `slooper` binary you launched. On Windows the exe is
   `slooper.exe`; the commands below are identical in PowerShell and cmd.

## Find the tools

The tool reference, with arguments and modes, is [MCP.md](MCP.md#tool-reference).
To dump the live table for your build:

```sh
cargo run --example mcp_tool_dump > mcp-tools.json
```

Each tool has `name`, `mode` (`read`, `write` or `destructive`), `idempotent`
and an argument `schema`. Use exact names and argument keys from that table.

## Write a script

Start from the skeleton, which is checked into the repo:
[docs/scripting/skeleton.slscript](scripting/skeleton.slscript).

```jsonl
{"slscript":1,"mode":"write","name":"skeleton","vars":{"track":0,"vol":90}}
{"call":"mixer.set","args":{"track":"$track","control":"vol","value":"$vol"},"as":"m","expect":[{"path":"row.vol","eq":90}]}
{"call":"mixer.get","args":{"track":"$track"},"expect":[{"path":"vol","eq":90}]}
{"assert":[{"ref":"$m.row.vol","eq":90}]}
```

Rules:

- Line 1 (after comments and blank lines) is the header. `mode` is required.
  `mode` must be the highest tool mode the script uses: `read` for reads only,
  `write` for non-destructive writes, `destructive` for anything else.
- One JSON object per line. Full-line `#` comments and blank lines are fine.
- Steps: `call`, `poll`, `set`, `assert`, `for`/`end`, `note`. Table in
  [SCRIPTING-DESIGN.md §3](SCRIPTING-DESIGN.md#3-script-format-slscript-v1).
- `$name` substitutes a whole value (keeps numbers as numbers). `$name.path`
  reads a capture. `$$` is a literal `$`.
- No shell, no file writes, no clock, no random. A path that differs per
  machine is a `vars` default overridden with `--var`.

## Validate before running

Dry-run needs no running app. It checks every tool name, argument and mode,
and prints the planned call list:

```sh
slooper --run-script skeleton.slscript --dry-run
```

Add `--live` to also compare against the running instance (catches a script
written for a different build, and says whether the latch would refuse it):

```sh
slooper --run-script skeleton.slscript --dry-run --live
```

Validation runs before the first call. A typo never leaves the project half
changed.

## Run it

```sh
slooper --run-script skeleton.slscript
slooper --run-script skeleton.slscript --var track=2 --var vol=100
type skeleton.slscript | slooper --run-script -
```

PowerShell: `Get-Content skeleton.slscript | slooper --run-script -`.

Useful flags: `--max-mode read|write|destructive` (caps what you accept, default
`write`), `--log full|calls|none`, `--out <file>` (also writes the log and an
`<file>.exit` sidecar with the exit code; use this when you cannot read the
exit status directly).

Exit codes: `0` ok, `1` a call failed, `2` script invalid (nothing ran), `3`
no live instance, `4` refused by the read-only latch, `5` transport or UI
trouble, `6` an `expect`/`assert`/`poll` failed. The failing line is on stderr
as `error: <script>:<line>: <message>`.

## Invariants a script must not break

These are what the runner guarantees. Keep them in mind when you change a
script or the runner:

1. **Validate first.** Nothing runs until the whole script is checked.
2. **Stop at the first failure**, unless that step is `"optional":true`.
3. **Never retry a write that may still be queued** (`-32002` exits 5).
   Retrying a non-idempotent write would apply it twice.
4. **Same script + same `--var` + same project state = same request bytes.**
   Test it with `--log calls`.
5. **No self-protection bypass.** A script cannot change `mcp_enabled`,
   `mcp_port` or `mcp_read_only`. The Settings toggle is the only lever.
6. **Undo is bypassed.** MCP writes do not go on the undo stack. For risky
   edits, first save the project under a scratch name.

## Prompt skeleton for an agent

Paste this to an agent that should write a script. Fill in the task line.

```text
Write a .slscript for slooper (format: docs/SCRIPTING.md; start from
docs/scripting/skeleton.slscript; tool table: docs/MCP.md or
`cargo run --example mcp_tool_dump`).

Task: <one sentence describing the setup or check>.

Rules:
- Header mode = the highest mode the steps need (read/write/destructive).
- Use only tool names and argument keys from the table. No other primitives.
- Put every per-machine value in "vars" with a default.
- Add an expect/assert to every step that changes state.
- Output only the .slscript text.

Then verify: slooper --run-script <file> --dry-run --live
```

## Pins

The skeleton above is the same file as `docs/scripting/skeleton.slscript`.
The pin `docs_scripting_skeleton_pinned_and_plans_offline` in
`src/mcp/tests.rs` fails if this page drifts from that file, and runs it
through the real planner.
