# Scripting slooper

A `.slscript` file is a list of steps. Each step calls one of the same
tools the MCP server exposes (see [MCP.md](MCP.md) for the full tool
reference). slooper runs the steps in order against the live app, stops at the first failure (unless that call is marked `"optional": true`), and
exits with a code that says why.

Scripts are data, not code. There are no loops over arbitrary expressions,
no functions, no clock or random numbers, and no file or network access from
inside a script. The same script on the same project makes the same calls in
the same order.

There are two ways to run one, and both work the same on Linux and Windows:

- [in the app](#run-a-script-in-the-app), from the command palette or a key.
  MCP can stay off.
- from a terminal, with `slooper --run-script`. This needs a running slooper
  with MCP on.

On Windows the terminal command attaches to the console you launched it from,
so run it from `cmd` or PowerShell, not from a double-click.

## Quick start

This is the terminal way. Enable MCP in slooper first
([MCP.md](MCP.md#enable-it)), then save this as `hello.slscript`:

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

## Run a script in the app

This example turns solo off on every track. Save it as `clear-solo.slscript`:

```jsonl
{"slscript":1,"mode":"write","name":"clear solo"}
# List the tracks, then turn solo off on each one.
{"call":"mixer.list","as":"m"}
{"for":"t","in":"$m.tracks","max":128}
{"call":"mixer.set","args":{"track":"$t.track","control":"solo","value":false},"expect":[{"path":"row.solo","eq":false}]}
{"end":true}
```

1. **Add it.** Press `Ctrl+K`, choose **add script…** and pick the file. Nothing
   runs yet. The script is now an action called *clear solo*, the `name` in its
   first line.
2. **Give it a key** (optional). Open Settings → **MIDI + KEYBOARD BINDINGS**. In
   the *clear solo* row at the end of the list, click the `—` cell and press a
   key, for example `Ctrl+Shift+J`. A key that is already in use is refused.
3. **Dry-run it.** Press the key, or press `Ctrl+K`, type `clear solo` and press
   `Enter`. slooper checks the file and shows every call it plans, without
   running any:

   ```text
   line 3 · read · mixer.list {}
   line 5 · write · up to 128 times · mixer.set {"control":"solo","track":"<$t.track>","value":false}
   ```

   `<$t.track>` is filled in during the run. Click **Cancel** to change nothing.
4. **Run it.** Do the same again and click **Run**. With 8 tracks, the top bar
   then says `clear-solo.slscript finished: 9 steps`: one for the list and one
   per track. Undo may not cover everything a script changes, so save first.

To stop a script that is still running, use its key or its palette row again.
What it already changed stays. If a script cannot run, or stops early, a notice
names the line and the reason.

What a script may do in the app:

- **Its `mode` is the limit.** With `"mode":"read"`, this example is refused
  before the question, because `mixer.set` writes. See [Modes](#modes).
- **You approve every run.** The question says whether the script only reads, can
  change things or can delete them. You cannot turn the question off.
- **Read-only wins.** If **read-only (the agent may not write)** is ticked under
  Settings → **AUTOMATION (MCP)**, a script that writes is refused, even with the
  MCP server off. A script that only reads still runs.
- **`vars` keep their defaults.** `--var` and the other options are for the
  terminal only.

slooper remembers where the file is, not what it says. Edit the file and the next
run uses the new text, after a new check and question. For removing scripts and
the other details, see
[USAGE.md](USAGE.md#driving-slooper-from-an-agent-mcp).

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

On the command line there is a second limit, `--max-mode`. It is `write` unless
you set it, so a script that calls a destructive tool also needs
`--max-mode destructive`. In the app, your answer to the question is that limit.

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
