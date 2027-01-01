# Scripting slooper

A `.slscript` file is a list of steps. Each step calls one of the same
tools the MCP server exposes (see [MCP.md](MCP.md) for the full tool
reference). slooper runs the steps in order against the live app, stops at the first failure (unless that call is marked `"optional": true`), and
exits with a code that says why.

Scripts are data, not code. There are no loops over arbitrary expressions,
no functions, no clock or random numbers, and no file or network access from
inside a script. The same script on the same project makes the same calls in
the same order.

The runner is `slooper --run-script`. It works on Linux and Windows the same
way. On Windows it attaches to the console you launched it from, so run it
from `cmd` or PowerShell, not from a double-click.

## Quick start

Enable MCP in slooper first ([MCP.md](MCP.md#enable-it)), then save this as
`hello.slscript`:

```slscript
{"slscript":1,"mode":"write","name":"hello"}
# Set track 0 to 0 dB and centre the pan, then check the level.
{"call":"mixer.set","args":{"track":0,"control":"vol","value":115}}
{"call":"mixer.set","args":{"track":0,"control":"pan","value":64}}
{"call":"mixer.get","args":{"track":0},"expect":[{"path":"vol","eq":115}]}
```

Check it without touching the project, then run it:

```sh
slooper --run-script hello.slscript --dry-run
slooper --run-script hello.slscript
echo "exit $?"
```

`--dry-run` prints the plan and exits 0 if the script is valid. It needs no
running instance. Add `--live` to also check the script against the running
app's own tool list.

## Format

- UTF-8, one JSON object per line. `\n` or `\r\n` line endings both work.
- Blank lines and lines starting with `#` are ignored. They still count for
  line numbers in error messages.
- The first non-comment line is the header. `mode` is required and is
  `read`, `write` or `destructive`. It is the highest kind of tool the
  script may call. `vars` declares defaults you can override with `--var`.

| Step | Shape | What it does |
| --- | --- | --- |
| call | `{"call":"tool","args":{…},"as":"name","expect":[…]}` | One tool call. `as` keeps the result under `$name`. `expect` checks it. |
| poll | `{"poll":"tool","args":{…},"until":[…],"every_ms":250,"max":240}` | Repeats a **read** tool until `until` holds. Fails if `max` is reached. |
| set | `{"set":"n","value":"$name.path"}` | Stores a value in a variable. |
| assert | `{"assert":[{"ref":"$name.path","eq":3}]}` | Checks a captured value without a call. |
| for | `{"for":"i","range":[0,16]}` … `{"end":true}` | Runs the lines in between once per value. `range` is `[start, end)`. `in` takes a list. |
| for over a result | `{"for":"t","in":"$m.tracks","max":64}` … `{"end":true}` | The same, once per item of a list an earlier call returned. `max` is required. A longer list stops the script before the first item. |
| note | `{"note":"text"}` | A comment. It is not printed. |

Conditions in `expect`, `until` and `assert` use `path` or `ref` and one of
`eq ne gt gte lt lte exists`.

Variables: a JSON string that is exactly `"$name"` or `"$name.path"` is
replaced by the typed value, so numbers stay numbers. `"${name}"` inside a
longer string inserts the value as text. `"$$"` is a literal `$`.

## Modes

A tool's kind decides which mode it needs. A `read` script can only call
read tools. A `write` script can also change state. A `destructive` script
can also remove things, such as `clips.delete` or `project.load`. A script
that calls a tool above its declared mode is refused before anything runs.

The CLI can lower the cap further with `--max-mode read|write|destructive`.

Scripts cannot change the MCP settings themselves. `settings.set` on
`mcp_enabled`, `mcp_port` or `mcp_read_only` is refused.

## Command reference

```sh
slooper --run-script <file|->      # `-` reads the script from stdin
    [--dry-run [--live]]           # plan only; --live also checks the running app
    [--var name=value]...          # override a header var (value is JSON if it parses)
    [--max-mode read|write|destructive]
    [--log full|calls|none]        # what goes to stdout (default full)
    [--out <file>]                 # also write the log to <file>, and the exit code to <file>.exit
    [--endpoint <file>]            # use this endpoint file instead of the default one
```

Output is one JSON line per step, then a final line:

```json
{"done":true,"exit":0,"steps":3}
```

`--log calls` keeps only the ordered call stream, with no results. Use it when
you want to compare two runs. `--log none` prints only the final line.

On Windows, `--out` is the reliable way to get the exit code into a script:
read `<file>.exit` after the run.

## Exit codes

| Code | Meaning |
| --- | --- |
| 0 | Every step ran and passed. |
| 1 | A call failed (the tool reported an error). |
| 2 | The script or the arguments are invalid. Nothing was run. |
| 3 | No running slooper with MCP on. |
| 4 | The app's read-only setting refused a write. |
| 5 | The app did not answer in time. The command may still run, so check the project before you retry. |
| 6 | An `expect`, `assert` or `poll` condition was not met, or a loop's result list was longer than its `max`. |

An error tied to a script line names it, for example
`error: hello.slscript:4: …`.

## Determinism

- The same script with the same `--var`s on the same project makes the same calls; `--log full` output also carries
  live results, which can differ between runs.
- Steps run one at a time, in file order. Loops run in index order.
- Validation runs before the first call. A typo in line 40 changes nothing.
- A `poll` is one step in the log, however many times it checked. How many
  attempts it used goes to stderr only, so timing never changes the log.
- Some reads change with time: `backend.stats` counters and `export.status`
  progress. A script that compares them will see different values from run to
  run. Compare call streams with `--log calls` instead.

## Errors

- A failed call stops the script with exit 1. Use `"optional":true` on a call
  to keep going past that one failure.
- A `expect` mismatch stops with exit 6.
- Some calls return immediately but finish later (for example
  `export.render`). Follow them with a `poll` on the matching status tool.
- Exit 5 means the app is busy or did not reply in time. The command may
  still run. Look at the project before you run the script again.

## Recipes

### 1. Batch-mute tracks

Mute tracks 2 through 5. A `for` loop keeps the list in one place.

```slscript
{"slscript":1,"mode":"write","name":"batch-mute"}
{"for":"t","in":[2,3,4,5]}
{"call":"mixer.set","args":{"track":"$t","control":"mute","value":true}}
{"end":true}
{"call":"mixer.get","args":{"track":2},"expect":[{"path":"mute","eq":true}]}
```

### 2. Render stems

Render each track that reaches MASTER to its own file. `export.render` returns at
once, so a `poll` waits for the job to finish.

```slscript
{"slscript":1,"mode":"write","name":"render-stems","vars":{"dir":"/tmp/stems"}}
{"call":"export.render","args":{"scope":"tracks","format":"wav","path":"$dir","overwrite":true},"as":"r"}
{"poll":"export.status","args":{},"until":[{"path":"state","eq":"done"}],"every_ms":500,"max":240,"as":"st"}
{"assert":[{"ref":"$st.ok","eq":true}]}
```

On Windows, pass a Windows path for `dir`, for example
`--var dir=C:\\stems` in `cmd`. Quote it so the shell keeps the backslashes.

### 3. Set section tempos

Give a project three tempo sections: 120 bpm up to bar 8, then 90 bpm in 3/4,
then 140 bpm from bar 16. Bars are 1-based. The first section starts at bar 1
and is edited with `index` 0. Each call is one undo step. The last line reads
the map back and checks it.

```slscript
{"slscript":1,"mode":"write","name":"section-tempos"}
{"call":"tempo.sections.set","args":{"index":0,"bpm":120}}
{"call":"tempo.sections.add","args":{"bar":8,"bpm":90,"beats":3}}
{"call":"tempo.sections.add","args":{"bar":16,"bpm":140,"beats":4}}
{"call":"tempo.sections.list","args":{},"expect":[{"path":"count","eq":3},{"path":"sections.1.bpm","eq":90},{"path":"sections.2.bar","eq":16}]}
```

## Writing scripts with an agent

Agents use the same tools as any MCP client ([MCP.md](MCP.md)).

1. **Discover tools.** Dump the live table for your build:
   `cargo run --example mcp_tool_dump > mcp-tools.json`. Use exact tool
   names and argument keys from it.
2. **Start from the skeleton** ([docs/scripting/skeleton.slscript](scripting/skeleton.slscript)); its steps are:

```jsonl
{"slscript":1,"mode":"write","name":"skeleton","vars":{"track":0,"vol":90}}
{"call":"mixer.set","args":{"track":"$track","control":"vol","value":"$vol"},"as":"m","expect":[{"path":"row.vol","eq":90}]}
{"call":"mixer.get","args":{"track":"$track"},"expect":[{"path":"vol","eq":90}]}
{"assert":[{"ref":"$m.row.vol","eq":90}]}
```
3. **Dry-run offline, then live:**
   `slooper --run-script skeleton.slscript --dry-run` (no app needed), then
   add `--live` to compare with the running instance.
4. **Run** with `slooper --run-script skeleton.slscript`. Check the exit code
   and the stdout log. Exit `2` means nothing ran.

Invariants a script must not break: validate before the first call; stop at
the first failure; never retry a write that may still be queued (`-32002`
exits 5); same script + same `--var` + same project = same request bytes; no
self-protection bypass (`mcp_enabled`, `mcp_port`, `mcp_read_only` cannot be
set by a script).

Prompt skeleton for an agent:

```text
Write a .slscript for slooper (format: docs/SCRIPTING.md; start from
docs/scripting/skeleton.slscript; tool table: docs/MCP.md or
`cargo run --example mcp_tool_dump`).

Task: <one sentence describing the setup or check>.

Rules:
- Header mode = the highest mode the steps need (read/write/destructive).
- Use only tool names and argument keys from the table.
- Put every per-machine value in "vars" with a default.
- Add an expect/assert to every step that changes state.
- Output only the .slscript text.

Then verify: slooper --run-script <file> --dry-run --live
```

Design and open questions: [SCRIPTING-DESIGN.md](SCRIPTING-DESIGN.md).
