# Driving slooper from an agent (MCP)

slooper has a built-in [MCP](https://modelcontextprotocol.io) server. When
you enable it, an MCP client (Claude Desktop, Cline, coding agents…) talks
to **the running instance** and drives it live: settings, subwindow
arrangement, mixer, FX chains, the asset rack, plugin params, the sampler
key map, drum kits, MIDI patterns, the transport (play / stop / seek / tempo)
and project save / load, plus live backend health (xruns / DSP load). It is
off by default — no socket is opened until you tick it in Settings.

The registry today exposes **73 tools**; every one is documented below,
generated from the live registry itself.

## Enable it

Open **Settings ▸ AUTOMATION** (type `mcp` in the settings filter):

- **MCP server (control this instance)** — starts/stops immediately; a
  restart is never needed.
- **port** — loopback port to listen on, `47618` by default. `0` picks any
  free port; the port actually used is always in the endpoint file.
- **read-only (the agent may not write)** — a hard latch: every writing
  tool is refused until you untick it, reads keep working, and the agent's
  connection survives the flip (it applies to the very next tool call).

While running, the section shows `listening on 127.0.0.1:<port> — loopback
only` and the bearer token (hidden until you press *reveal*). The same
values live in the **endpoint file**:

| OS | location |
| --- | --- |
| Linux | `~/.local/share/slooper/mcp-endpoint.json` (honours `$XDG_DATA_HOME`) |
| Windows | `%LOCALAPPDATA%\slooper\mcp-endpoint.json` |

`SLOOPER_DATA_DIR=<dir>` overrides both. The file is JSON
`{port, token, pid, version, name}`, mode 0600 on Unix, and is removed
again when the server stops.

## Connect: the stdio bridge (recommended)

Most clients — Claude Desktop included — speak MCP over a stdio pipe, so
slooper ships a shim that turns that pipe into authenticated HTTP. Claude
Desktop's `claude_desktop_config.json` (same `mcpServers` shape in any
client's `mcp.json`):

```json
{
  "mcpServers": {
    "slooper": {
      "command": "slooper",
      "args": ["--mcp-bridge"]
    }
  }
}
```

Point `command` at your slooper binary (`C:\path\to\slooper.exe` on
Windows). The bridge re-reads the endpoint file **per request**, so an app
restart — new port, new token — is picked up with no client-side changes;
`mcp.json` never embeds the token. Start slooper with MCP enabled first:
until the endpoint file exists the bridge logs a hint to stderr and drops
lines.

## Connect: HTTP directly

For your own client, talk JSON-RPC 2.0 straight to the server:

- `POST http://127.0.0.1:<port>/mcp`
- headers `Authorization: Bearer <token>` and `Content-Type: application/json`
- methods: `tools/list`, `tools/call`, plus `initialize`
  (protocol eras 2024-11-05…2025-11-25, optional) and stateless
  `server/discover` (2026-07-28). JSON responses only — no SSE; `GET`
  answers 405.

Smoke test from a shell (`<port>`/`<token>` from the endpoint file):

```sh
curl -s -X POST http://127.0.0.1:<port>/mcp \
  -H "Authorization: Bearer <token>" \
  -H "Content-Type: application/json" \
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/call",
       "params":{"name":"core.echo","arguments":{"text":"hi"}}}'
```

On Windows the same works with `curl.exe` in PowerShell.

## Guard rails

- **Loopback only** — the bind address `127.0.0.1` is hardcoded; nothing
  reaches the network. Off by default; disabling closes every socket and
  deletes the endpoint file.
- **Requests are checked**: Host allow-list and Origin check (a browser
  page cannot drive-by — 403), then the bearer token (401). The token is a
  same-user secret: it defends against other programs in your browser, not
  against someone who owns your account and your files.
- **Bounded**: at most 8 live connections and 16 queued commands (full
  queue → JSON-RPC `-32001`); a call whose result hasn't reached the app's
  frame loop within 5 s gets `-32002`. Neither hangs the app or the client.
- **A panicking tool does not kill the DAW**: every tool runs inside a
  panic firewall (`-32000`, server keeps serving; the app's abort-on-panic
  hook stands down only inside it) and touches app state only on the UI
  frame loop, through the same setter seams the GUI uses. The firewall does
  not roll back: a tool that panicked mid-write can leave that one change
  half-applied, so re-read state after a `-32000`.
- **Read-only latch**: while ticked, write tools answer JSON-RPC error
  `-32003` until you untick it.

## Conventions the tools follow

- **Observed-then-ack** — write tools return the post-change state re-read
  through the same getters the read tools use; if the ack says it, it's
  true.
- **Units** are each setter seam's native currency: mixer values `0..=127`,
  plugin params in their declared `min..max` (presets' own numbers), MIDI
  notes `0..=127`, `start`/`len` in pattern ticks, every id 0-based.
- **Addresses** are stable keys, never slot positions: windows by id
  (`rack`, `binds`, `monitor`, `mixer`, `drums`, `master`, `settings`,
  `chain:<track>`, `synth:<track>`, `roll:<asset>`, … — `windows.list` is
  the live truth); everything else by flat indices (`track`, `row`, `slot`,
  `pad`, `lane`, `param`).
- **Annotations** — every descriptor carries `readOnlyHint` (the read-only
  latch's source of truth), `destructiveHint`, `idempotentHint`,
  `openWorldHint: false`.
- **Errors** — domain failures come back as a *successful* result with
  `isError: true` and `structuredContent.error` set to one of
  `invalid_params`, `not_found`, `out_of_range`, `wrong_kind`,
  `read_only`, `busy`, plus a message written to be actionable.

## Tool reference

The sections below are the live registry (names, descriptions, argument
schemas and annotations exactly as the server publishes them).
`*read.*` tools never change state and survive the read-only latch;
`*write.*` tools are refused while it is ticked.

### core — smoke test

#### `core.echo`
*read.* Round-trip a string through the live app (bridge demo / smoke test). Read-only: touches no state.

| argument | type | required | notes |
| --- | --- | --- | --- |
| `text` | string | yes | the text to echo back |

### settings.* — persisted configuration

#### `settings.list`
*read.* Every persisted setting with JSON type, current live value, requires-restart flag and unit/enum meta. Auto-derived from the config schema — always complete. Read-only.

No arguments.

#### `settings.get`
*read.* Read one setting's live value + schema entry (name, json_type, requires_restart, unit/enum meta where available). Read-only.

| argument | type | required | notes |
| --- | --- | --- | --- |
| `name` | string | yes | setting name from settings.list |

#### `settings.set`
*write.* Write one setting: validated (serde + ranges/enums), applied LIVE through the GUI's own setter seams when the field is hot-appliable, or persisted for the next start when it is not (requires_restart=true is then surfaced here and in settings.list). Echoes the observed post-change state. Unknown fields and bad values are refused with nothing changed.

`ui_theme` (v302, LIVE): the active custom-theme id. `settings.list` shows its `choices` — `builtin` plus every theme discovered in the themes folder; an unknown id is refused (`out_of_range`). `theme` (`dark`/`light`) keeps meaning "built-in variant" and is unchanged.

`shortcuts`: the whole keyboard table, one entry per action (read it, change entries, write it back). An entry is a key name (`"J"`), a combo (`"Ctrl+J"`, `"Shift+J"`, `"Ctrl+Shift+J"`), `"!"` for unbound or null for the default. A write that gives two actions the same combo is refused. `"F9"` is always the mixer layout key, so it is stored as unbound.

| argument | type | required | notes |
| --- | --- | --- | --- |
| `name` | string | yes | setting name from settings.list |
| `value` | any JSON | yes | new value; JSON type must match the field's json_type |

#### `settings.reload_themes`
*write.* Rescan the themes folder (the 'reload themes' palette command's own seam) so a theme file written after boot becomes a valid `ui_theme` choice, and return the diagnostics: found / valid / rejected counts, the first rejection's error (null when none), the status-line echo, the live `choices`, and per_entry rows {id, name, file, valid, diags[{severity, line, col, msg, rendered}]} — a rejected theme's reason is fetched here, a valid theme's warnings too. Never changes `ui_theme`.

No arguments.

### windows.* — subwindow arrangement

#### `windows.list`
*read.* List every window the agent can address: `windows` = the dock/floating roster (4 primaries + every dynamic window opened this session) with id, kind, title, open, docked, edge_name (left/right/bottom/top), rank along the edge, rect [x,y,w,h] (live dock rect when docked, float rect otherwise; null only for a window docked before its first drawn frame) and float_rect. `editors` = host-side native plugin editor windows (WM-managed; list/close only — see windows.move). Read-only: touches nothing.

No arguments.

#### `windows.open`
*write.* Open a window by id. Primaries (rack/binds/monitor/mixer) and drums/master/settings/chain:<track>/synths:<track> (synths:preview = the synth of previews without a track) always; synth:<track> opens the slider window ONLY for a bound script synth (unbound = not_found naming the ♪ picker — instruments bind outside chain.*; hosted-plugin = wrong_kind — its own editor is the surface); roll with optional {asset} (MIDI asset id — absent = fresh pattern); auto with optional {asset} (automation asset); params ONLY by target id (params:synth:<track> or params:chain:<track>:<row>, needs a live plugin instance); fx:<track>:<row> needs a script FX on that row (in chain: and fx: ids track 128 = MASTER). Native plugin EDITOR windows (vst:*, vstfx:*) are NOT opened here (crash-guarded GUI action) — an already-open editor id returns its state. Ack echoes the window through the windows.list getter.

| argument | type | required | notes |
| --- | --- | --- | --- |
| `asset` | integer | no | roll/auto only: asset id (assets.list). roll: MIDI asset (absent = fresh pattern); auto: automation asset; min 0 |
| `id` | string | yes | stable window id from windows.list (e.g. rack, mixer, drums, roll, chain:<track>, params:synth:<track>, params:chain:<track>:<row>, vst:<track>, vstfx:<track>:<row>) |

#### `windows.close`
*write.* Close a window by id (roster ids AND native plugin editor ids vst:<track> / vstfx:<track>:<row>, which close through the same in-place protocol the editor's X button uses — state chunks are harvested). Closes are idempotent for the agent: closing a closed window is a structured not_found, never a side effect. Ack echoes the closed window's state.

| argument | type | required | notes |
| --- | --- | --- | --- |
| `id` | string | yes | stable window id from windows.list (e.g. rack, mixer, drums, roll, chain:<track>, params:synth:<track>, params:chain:<track>:<row>, vst:<track>, vstfx:<track>:<row>) |

#### `windows.move`
*write.* Move a FLOATING window's top-left (viewport coordinates, screen points). The position is clamped so the title band stays reachable. Docked windows refuse (wrong_kind) — docked geometry belongs to the dock; call windows.undock first. Native editor windows (windows.editors) refuse: they are WM-managed top-levels (v1 boundary). Ack echoes the post-change rect.

| argument | type | required | notes |
| --- | --- | --- | --- |
| `id` | string | yes | stable window id from windows.list (e.g. rack, mixer, drums, roll, chain:<track>, params:synth:<track>, params:chain:<track>:<row>, vst:<track>, vstfx:<track>:<row>) |
| `x` | number | yes | window top-left x |
| `y` | number | yes | window top-left y |

#### `windows.resize`
*write.* Resize a FLOATING window (w, h in screen points; clamped to >=120x80 and <= the viewport). Docked windows refuse (wrong_kind — dock thickness is drag-only; undock first). Native editor windows refuse (WM-managed; v1 boundary). Ack echoes the post-change rect.

| argument | type | required | notes |
| --- | --- | --- | --- |
| `h` | number | yes | height >=80 |
| `id` | string | yes | stable window id from windows.list (e.g. rack, mixer, drums, roll, chain:<track>, params:synth:<track>, params:chain:<track>:<row>, vst:<track>, vstfx:<track>:<row>) |
| `w` | number | yes | width >=120 |

#### `windows.dock`
*write.* Dock a window onto an edge (edge: left|right|bottom|top or 0..3; rank: insertion slot along the edge, 0-based, default = tail; both echoed post-change). Ranks re-pack deterministically among the edge's tab groups, exactly like a mouse drop. Already-docked ids re-rank/re-edge. Native editor windows refuse (WM-managed; v1 boundary).

| argument | type | required | notes |
| --- | --- | --- | --- |
| `edge` | any JSON | yes | left \| right \| bottom \| top (or 0..3) |
| `id` | string | yes | stable window id from windows.list (e.g. rack, mixer, drums, roll, chain:<track>, params:synth:<track>, params:chain:<track>:<row>, vst:<track>, vstfx:<track>:<row>) |
| `rank` | integer | no | slot along the edge (0-based); default tail; min 0 |

#### `windows.undock`
*write.* Float a docked window (optional {x,y} top-left, clamped so the title band stays reachable; default = its dock rect, else the stock footprint). Already-floating ids echo unchanged (idempotent). Native editor windows refuse (WM-managed; v1 boundary). Ack echoes the post-change rect.

| argument | type | required | notes |
| --- | --- | --- | --- |
| `id` | string | yes | stable window id from windows.list (e.g. rack, mixer, drums, roll, chain:<track>, params:synth:<track>, params:chain:<track>:<row>, vst:<track>, vstfx:<track>:<row>) |
| `x` | number | no | optional new top-left x |
| `y` | number | no | optional new top-left y |

#### `windows.layout.save`
*write, not idempotent.* Capture the ENTIRE arrangement (every float rect, dock edge/rank, tab group and open flag) into a named layout template, persisted with the config. Re-capturing a name replaces it. The stock arrangement auto-persists across restarts on its own; templates are for variants. Named layouts also appear in the Windows menu.

| argument | type | required | notes |
| --- | --- | --- | --- |
| `name` | string | yes | template name (re-capture replaces) |

#### `windows.layout.restore`
*write.* Apply a saved layout template by name — the same machinery the Windows menu uses: all rects, dock slots, tab groups and visibility (windows that need a live target, e.g. params, keep their geometry but reopen through their own tool). Unknown names list the saved layouts. Ack echoes the roster.

| argument | type | required | notes |
| --- | --- | --- | --- |
| `name` | string | yes | saved template name |

### mixer.* — track levels and gates

#### `mixer.list`
*read.* Every track's live mixer state (vol/gain/pan/color/sidechain sends, plus the solo / mute / record-arm gates) plus the master-out volume, in the seams' native units. Read-only.

No arguments.

#### `mixer.get`
*read.* One track's mixer state — levels, gates (solo / mute / arm) included (omit `track` for the master-out entry). Read-only.

| argument | type | required | notes |
| --- | --- | --- | --- |
| `track` | integer | no | 0-based track index |

#### `mixer.set`
*write.* Write one mixer control through the GUI's own setter seams. Controls: vol | gain | pan | color | sc_send | route | solo | mute | arm | chain_on (need track) and master_vol (no track). Mixer values are MIDI-range ints 0..=127 (vol: 0=-inf, 115=0 dB; gain: 80=0 dB; pan: 64=centre); color = palette index 0..9 or null; sc_send = array of destination track indices; route = array of destinations ("master", 255, or 0-based track index; empty = master-only · cycle-closing destinations are refused · the set lives in the project save). solo / mute / arm take BOOLEANS: solo = the v215 solo button (additive multi-solo; mute still wins); mute = the track_on inverse (the strip's on/mute button); arm = the REC/STOP button · arming rolls the transport (v169) and arms the track's ticked sources, the audio-take flag lands on the audio manager thread (a fraction of a second) while MIDI/auto arming is immediate — poll mixer.get to confirm. chain_on takes a BOOLEAN: the track's whole mixer FX chain on/off (v402; false = every slot is skipped and the dry signal passes, crossfaded click-free; plugin state and per-slot bypass untouched; persists in the project save). Echoes the observed post-change state.

| argument | type | required | notes |
| --- | --- | --- | --- |
| `control` | string | yes | vol \| gain \| pan \| color \| sc_send \| route \| solo \| mute \| arm \| chain_on \| master_vol |
| `track` | integer | no | 0-based track index (omit only for master_vol) |
| `value` | any JSON | yes | MIDI 0..=127 int; color: palette int 0..9 or null; sc_send: array of destination track indices; route: array of "master"/255/track-index entries; solo/mute/arm/chain_on: boolean |

### chain.* — FX chains

**Addressing (v313).** `chain.list` / `chain.pick` / `chain.remove` take `track` as a 0-based integer (a track's chain) **or the string `"master"` (case-insensitive) for the MASTER OUT chain** — the same row table the MASTER OUT window's FX row edits, persisted as the project's `master_chain`. The master bus hosts **script effects only** (v272): `chain.pick {track:"master", plugin:<plugin path/name>}` is refused `wrong_kind` naming the track-chain route. Every ack/echo is the track contract unchanged, except the echoed `track` field is `"master"` instead of an integer. An out-of-range or malformed `track` is refused with the supported spellings named.

#### `chain.catalog`
*read.* What chain.pick can place: effect scripts (id = stem) and scanned plugins (id = file path; name also accepted), with kind, instrument flag and scan errors — the same two combos the MIXER CHAIN window shows. The first call starts the plugin scan itself (no window needed); `scanning`/`scanned`/`count`/`failed`/`scan_note` report the true scan state — poll until `scanned=true`. Read-only.

No arguments.

#### `chain.list`
*read.* One track's live effect chain: every slot with kind, name, id, status (loading | ready | failed | dead), bypass, latency_samples (the plugin's reported latency; 0 for scripts and loading rows) and editor_open. track:"master" addresses the MASTER OUT chain (script effects only). Read-only.

| argument | type | required | notes |
| --- | --- | --- | --- |
| `track` | integer \| string | yes | 0-based track index, or "master" for the MASTER OUT chain |

#### `chain.pick`
*write, not idempotent.* Append an effect to a track's chain — the exact “+ effect” / “+ VST plugin” combo code path. `plugin` is an id or exact name from chain.catalog. Scripts ack status=“added”; plugins ack status=“loading” (async probe on the plugin thread — poll chain.list until status=“ready”). Optional `slot` relocates the new row (insert semantics). Instruments are refused — they bind via `instrument.bind` (the ♪ picker's seam). A plugin needle starts the plugin scan itself when none has run; while it is still in flight the answer is the retryable `busy` (never `not_found`) — retry in a few seconds. track:"master" addresses the MASTER OUT chain, which hosts script effects only (a plugin needle is refused with wrong_kind).

| argument | type | required | notes |
| --- | --- | --- | --- |
| `plugin` | string | yes | script stem or plugin path/name from chain.catalog; `path#plugin_id` picks one plugin of a multi-plugin file |
| `slot` | integer | no | optional final slot index (default: append) |
| `track` | integer \| string | yes | 0-based track index, or "master" for the MASTER OUT chain |

#### `chain.remove`
*write, destructive, not idempotent.* Remove one chain slot (the row's ✕ button seam: rebuild + persist + echo; a hosted plugin instance is held, then destroyed on the plugin thread exactly as the GUI path does). track:"master" removes from the MASTER OUT chain.

| argument | type | required | notes |
| --- | --- | --- | --- |
| `slot` | integer | yes | slot index from chain.list |
| `track` | integer \| string | yes | 0-based track index, or "master" for the MASTER OUT chain |

### instrument.* — binding instruments (♪)

Binding a synth or plugin instrument to a track was GUI-only until v315 (the "♪" combo on the track header / mixer strip). These tools are that combo's own code path (`set_track_synth_stem_opt`: stem → rebuild → engine `SetTrackSynth` → persist → status echo), so agents can instantiate synths/VSTi on a fresh project without fixture smuggling. An agent call never opens the plugin's editor window (`windows.*` owns window state); the picker's own click does.

#### `instrument.list`
*read.* The ♪ picker as data: every bindable instrument (bundled script synths: `id` = stem; scanned plugin instruments: `id` = file path, plus `bind` = the exact stem string, e.g. `vst3:/path/x.vst3`, or `vst3:/path/suite.vst3#<class id>` for one plugin of a suite) and each track's current binding (`binding`, `kind` none|script|plugin|default, `name`, `status` none|loading|ready|failed, `live`, `native`). Optional `track` narrows the binding rows to one track. The first call starts the plugin scan itself (no window needed); `scanning`/`scanned`/`count`/`scan_note` report the true scan state — poll until `scanned=true`. Read-only.

| argument | type | required | notes |
| --- | --- | --- | --- |
| `track` | integer | no | optional 0-based track index (narrows `tracks` to that row) |

#### `instrument.bind`
*write, idempotent.* Bind an instrument to a track — the ♪ picker's own click path. `instrument` is a script synth stem (piano, sampler, drums, …), a scanned plugin instrument's file path or exact name, or the exact `bind` string from `instrument.list`. Script synths ack `status:"bound"` with the observed live instance row; hosted plugins ack `status:"loading"` (async load on the plugin thread — poll `instrument.list` until the track's status is `"ready"`, or `"failed"`: the binding persists either way, exactly like the GUI picker). Effects and non-instrument plugins are refused `wrong_kind` (they go on `chain.pick`); a re-bind of the already-active instrument acks `status:"already_bound"` and changes nothing (a re-bind would reset the synth's parameters). A plugin needle starts the plugin scan itself when none has run; while it is still in flight the answer is the retryable `busy`.

| argument | type | required | notes |
| --- | --- | --- | --- |
| `track` | integer | yes | 0-based track index |
| `instrument` | string | yes | script stem, plugin path/name, or `bind` string from instrument.list |

#### `instrument.unbind`
*write, destructive, idempotent.* Unbind a track's instrument — the picker's "piano — default" row: the track returns to the default (a MIDI-carrying track plays through its own default piano instance; a track with no MIDI clips holds no instance). A hosted plugin instance is destroyed on the plugin thread exactly as the GUI path does; an in-flight plugin load is superseded. Acks the observed post-state plus the pre-state under `was`; an already-unbound track acks `status:"already_unbound"`.

| argument | type | required | notes |
| --- | --- | --- | --- |
| `track` | integer | yes | 0-based track index |

### assets.* — the asset rack

#### `assets.list`
*read.* The asset rack: every scanned rack folder (files with kind and path) and the live asset table (asset = 0-based table id). Read-only.

No arguments.

Folder indexing is asynchronous (v286): a rack folder is indexed on a worker
thread, never on the UI thread — this call always answers instantly, even for
a 16k-file rack. A folder that is mid-scan reports `"indexing": true` and its
file list may be partial; re-read `assets.list` after the flag clears. Every
call also kicks a background refresh for folders with no scan in flight, so
repeated reads converge on the current disk state.

#### `assets.import`
*write.* Import a file into the live rack (the OS-drop seam: `ensure_asset` decodes + dedups; the source file is NEVER modified) or add a folder as a new rack root (the drop-a-folder seam). Echoes the new table entry.

A folder import answers immediately with `"indexing": true` (v286): the tree
scan indexes on a worker thread, the rack count grows progressively, and the
status line lands the historic `rack: added folder … (N file(s))` echo when
the index completes. File imports stay synchronous (decode is fast).

| argument | type | required | notes |
| --- | --- | --- | --- |
| `path` | string | yes | file (.wav/.aiff/.flac/.mid/.slauto …) or folder path |

#### `assets.remove`
*write, destructive, not idempotent.* Delete by table id (`asset`: table-only removal, ids remap — the remove_asset_at seam) or by file `path` (the rack ✕ seam — deletes from disk, REFUSED unless the file sits inside a scanned rack folder: foreign files are never mutated). Either way its clips, sampler key-map slots and drum pad sounds go too.

| argument | type | required | notes |
| --- | --- | --- | --- |
| `asset` | integer | no | asset table id from assets.list |
| `path` | string | no | rack file path (must be inside a rack folder) |

#### `assets.assign`
*write, not idempotent.* The rack-drag drop seams as a direct call. target=“sampler”: becomes the bound script synth's asset (needs a script synth on the track). target=“keymap”: adds a sampler key-map slot (C3, the “no samples mapped” drop zone). target=“pad” (+ pad: N): the drum kit pad sound (the pad-row file-drop seam). target=“channel” (+ optional lane, pos in samples): places the asset as a clip on the arrange grid (the lane-strip drop contract). Source = `asset` (table id) or `path` (imported first via the same seam). Mixer values are MIDI-range ints 0..=127; asset ids are table indices.

| argument | type | required | notes |
| --- | --- | --- | --- |
| `asset` | integer | no | asset table id (or give path) |
| `lane` | integer | no | lane index, default 0 (target=channel) |
| `pad` | integer | no | pad index (target=pad) |
| `path` | string | no | file to import-then-assign (or give asset) |
| `pos` | integer | no | clip position in samples, default 0 (target=channel) |
| `target` | string | yes | sampler \| keymap \| pad \| channel |
| `track` | integer | yes | 0-based track index |

### plugins.* — catalog and instances (read-only survey)

#### `plugins.list`
*read.* The installed native-plugin catalog: every bundled effect and synth script (plus the user's own scripts) with its full param schema (name, min/max, unit, step, enum labels). Auto-derived from the live registries — always complete. Read-only.

| argument | type | required | notes |
| --- | --- | --- | --- |
| `kind` | string | no | filter the catalog (default all); one of: `all`, `effect`, `synth` |

#### `plugins.instances`
*read.* Every instantiated plugin in the live project: each track's instrument and each FX chain slot, with its address ({track} or {track,row}) for the plugin.* tools. Hosted plugins are listed but flagged native:false. Read-only.

| argument | type | required | notes |
| --- | --- | --- | --- |
| `track` | integer | no | 0-based track index (omit for all tracks); min 0 |

### plugin.* — one live native plugin instance

#### `plugin.describe`
*read.* Identity + param schema of one live native plugin instance (track synth when "row" is omitted; FX chain slot otherwise): stem, author, sidechain/stereo flags, and per param index/name/min/max/default/unit/step/enum labels. Read-only.

| argument | type | required | notes |
| --- | --- | --- | --- |
| `row` | integer | no | 0-based FX chain row; OMIT for the track's synth target; min 0 |
| `track` | integer | yes | 0-based track index; min 0 |

#### `plugin.params`
*read.* Live values + full metadata of every param of one native plugin instance. Values are in each param's declared min..max range (the engine's own storage currency — the same numbers preset files carry); enums report the chosen label as "human". Read-only.

| argument | type | required | notes |
| --- | --- | --- | --- |
| `row` | integer | no | 0-based FX chain row; OMIT for the track's synth target; min 0 |
| `track` | integer | yes | 0-based track index; min 0 |

#### `plugin.param.get`
*read.* Read one param (value + human string + schema entry) of a native plugin instance. Read-only.

| argument | type | required | notes |
| --- | --- | --- | --- |
| `param` | integer | yes | 0-based param index (see plugin.params); min 0 |
| `row` | integer | no | 0-based FX chain row; OMIT for the track's synth target; min 0 |
| `track` | integer | yes | 0-based track index; min 0 |

#### `plugin.param.set`
*write.* Set one param on the LIVE instance through the GUI's own setter seam (rows, live atomics and persistence all move; the next RT block hears it). Value in the param's declared range; enum params must land on a labeled slot. Ack echoes the observed post-change value.

| argument | type | required | notes |
| --- | --- | --- | --- |
| `param` | integer | yes | 0-based param index (see plugin.params); min 0 |
| `row` | integer | no | 0-based FX chain row; OMIT for the track's synth target; min 0 |
| `track` | integer | yes | 0-based track index; min 0 |
| `value` | number | yes | new value in the param's declared min..max range (enum params: exactly a labeled slot value) |

#### `plugin.preset.list`
*read.* Named presets for the target instance's REAL storage: FX chain slot -> the fx user-preset folder (+ built-in factory presets), track synth -> data-dir synth-presets, sampler track with surface="map" -> the sampler key-map presets. Read-only.

| argument | type | required | notes |
| --- | --- | --- | --- |
| `row` | integer | no | 0-based FX chain row; OMIT for the track's synth target; min 0 |
| `surface` | string | no | synth target only: "params" slider presets (default) or "map" sampler key-map presets (sampler tracks); one of: `params`, `map` |
| `track` | integer | yes | 0-based track index; min 0 |

#### `plugin.preset.save`
*write.* Snapshot the instance's live state into its real preset-bar storage (same sanitizer, same folders the GUI bar uses). Names are sanitized; the ack returns the stored name.

| argument | type | required | notes |
| --- | --- | --- | --- |
| `name` | string | yes | preset name (sanitized on disk) |
| `row` | integer | no | 0-based FX chain row; OMIT for the track's synth target; min 0 |
| `surface` | string | no | one of: `params`, `map` |
| `track` | integer | yes | 0-based track index; min 0 |

#### `plugin.preset.load`
*write.* Load a named preset onto the live instance through the GUI's own load path (fxgui's shared pair applier / the synth & sampler map preset loaders). Ack carries the observed post-load state.

| argument | type | required | notes |
| --- | --- | --- | --- |
| `name` | string | yes |  |
| `row` | integer | no | 0-based FX chain row; OMIT for the track's synth target; min 0 |
| `surface` | string | no | one of: `params`, `map` |
| `track` | integer | yes | 0-based track index; min 0 |

### sampler.* — the sampler key map

#### `sampler.map.get`
*read.* The bundled sampler's key map for a track, DECOMPOSED: dense slots of {slot, asset path, asset_id (rack index, null = missing), root 0..127, vel 1..127} plus mode (0 cutoff / 1 crossfade) and the per-root velocity-layer view. Read-only.

| argument | type | required | notes |
| --- | --- | --- | --- |
| `track` | integer | yes | 0-based track index (must play the sampler); min 0 |

#### `sampler.map.set`
*write.* Edit one sampler key-map slot (or the map mode) and publish it through the v51 seam — the live instance hears it immediately. slot == count appends. Assets must already be in the rack (asset_id table index, or exact path). vel is the layer's recorded-
         dynamics unity point.

| argument | type | required | notes |
| --- | --- | --- | --- |
| `asset_id` | integer | no | rack table index (audio asset); min 0 |
| `mode` | integer | no | 0 cutoff, 1 crossfade; min 0; max 1 |
| `path` | string | no | exact rack asset path (alternative to asset_id) |
| `root` | integer | no | MIDI root note; min 0; max 127 |
| `slot` | integer | no | dense slot index (== count appends); min 0 |
| `track` | integer | yes | 0-based track index (must play the sampler); min 0 |
| `vel` | integer | no | min 1; max 127 |

#### `sampler.layers.add`
*write, not idempotent.* Add a velocity LAYER: append a slot on a root note (several slots share a root and switch by note velocity per the map mode). Publishes through the v51 seam.

| argument | type | required | notes |
| --- | --- | --- | --- |
| `asset_id` | integer | no | min 0 |
| `path` | string | no |  |
| `root` | integer | yes | min 0; max 127 |
| `track` | integer | yes | 0-based track index (must play the sampler); min 0 |
| `vel` | integer | no | unity point of this layer (default 127); min 1; max 127 |

#### `sampler.layers.remove`
*write, destructive.* Remove one key-map slot by dense index (layers shift down; the map re-publishes).

| argument | type | required | notes |
| --- | --- | --- | --- |
| `slot` | integer | yes | min 0 |
| `track` | integer | yes | 0-based track index (must play the sampler); min 0 |

### drum.* — the drum kit

#### `drum.kit.get`
*read.* One track's drum kit (v30 R1 kits are per track): pads with name, rack path, asset_id, default velocity and mute. Read-only.

| argument | type | required | notes |
| --- | --- | --- | --- |
| `track` | integer | yes | 0-based track index; min 0 |

#### `drum.pad.set`
*write.* Edit one drum pad (sound via rack asset_id/path, default velocity 1..127, mute, name) through the kit's own resolve+persist seam.

| argument | type | required | notes |
| --- | --- | --- | --- |
| `asset_id` | integer | no | min 0 |
| `muted` | boolean | no |  |
| `name` | string | no |  |
| `pad` | integer | yes | min 0 |
| `path` | string | no |  |
| `track` | integer | yes | 0-based track index; min 0 |
| `vel` | integer | no | min 1; max 127 |

#### `drum.preset.list`
*read.* Named drum-kit presets (the v69 user-kit folder). Read-only.

No arguments.

#### `drum.preset.save`
*write.* Save one track's kit as a named preset (v69 storage, shared sanitizer).

| argument | type | required | notes |
| --- | --- | --- | --- |
| `name` | string | yes |  |
| `track` | integer | yes | 0-based track index; min 0 |

#### `drum.preset.load`
*write.* Load a named kit preset onto a track through the v69 loader (pads re-link against this project's rack). Ack carries the observed kit.

| argument | type | required | notes |
| --- | --- | --- | --- |
| `name` | string | yes |  |
| `track` | integer | yes | 0-based track index; min 0 |

### midi.* — MIDI pattern assets (piano-roll data)

#### `midi.get`
*read.* Read a MIDI pattern asset: bpm, length, and its notes {note, vel, start, len, ch, press} (start/len in ticks; the reply carries the numeric `ppq`, 480). Read-only.

| argument | type | required | notes |
| --- | --- | --- | --- |
| `asset` | integer | yes | 0-based rack id of a MIDI pattern asset; min 0 |

#### `midi.note.set`
*write.* Add/overwrite ONE note (pitch+start is the key) in a pattern asset and commit through the piano roll's in-place seam (.mid save + engine pattern table) — every clip already pointing at the asset plays the update. Same-pitch notes never overlap (a .mid cannot hold that): the note that starts later wins, an earlier same-pitch note running past its start is TRIMMED to end there, and the ack reports trimmed/replaced. A note past the pattern end GROWS it (whole bars; ack carries len_ticks_before/len_ticks_after, status names the growth); growth beyond 64 bars is refused out_of_range.

| argument | type | required | notes |
| --- | --- | --- | --- |
| `asset` | integer | yes | min 0 |
| `ch` | integer | no | min 0; max 15 |
| `len` | integer | no | ticks (default 480 = 1 beat); min 1 |
| `note` | integer | yes | min 0; max 127 |
| `press` | integer | no | min 0; max 127 |
| `start` | integer | no | ticks (default 0); min 0 |
| `vel` | integer | no | default 100; min 1; max 127 |

#### `midi.note.remove`
*write, destructive.* Remove note(s) from a pattern asset: {note} drops the whole pitch row, {note,start} drops one hit. Commits through the roll's in-place seam.

| argument | type | required | notes |
| --- | --- | --- | --- |
| `asset` | integer | yes | min 0 |
| `note` | integer | yes | min 0; max 127 |
| `start` | integer | no | min 0 |

### transport.* — play, stop, seek, tempo

#### `transport.get`
*read.* The live transport: playing, recording (+ which tracks are record-armed), playhead position (samples, seconds, 1-based bar.beat), project length (the CONTENT length - end of the last clip/asset; the playhead is not capped there), loop on/region, grid tempo (bpm) and beats per measure, metronome on/off, engine sample rate. Read-only.

No arguments.

#### `transport.set`
*write.* Write any subset of the transport through the GUI's own seams (PLAY/STOP button, playhead seek, loop checkbox, METRO button, the bpm/beat boxes). Every field is optional but at least one is required; all are validated BEFORE any is applied, and applied in the order tempo, loop, metronome, position, playing (so a seek + play starts from the new position). `playing:true` starts AT the playhead and rolls on past the project end until STOP (v474: no restart at the top; loop still wraps at the loop region). Position is ONE of `position` (engine samples), `seconds` or `bar` (1-based bar number, seeks to its start). Echoes the observed post-change transport.

| argument | type | required | notes |
| --- | --- | --- | --- |
| `bar` | integer | no | playhead to the start of this 1-based bar of the grid (alternative to position) |
| `beats` | integer | no | beats per measure 1..=16 |
| `bpm` | integer | no | grid tempo 20..=300 |
| `loop` | boolean | no | loop checkbox: the playhead wraps at the loop region end |
| `metronome` | boolean | no | metronome click on/off |
| `playing` | boolean | no | true = PLAY (from the playhead), false = STOP (the playhead holds) |
| `position` | integer | no | playhead in engine samples (>= 0; no project-end cap - only the SEEK_MAX sanity bound applies (v456/v561)) |
| `seconds` | number | no | playhead in seconds (alternative to position) |

### project.* — save, list, load

#### `project.list`
*read.* The saved projects in the project folder (newest first): name (the stem project.save/project.load take), path, which one is the CURRENT project (null = untitled), and the folder itself. Read-only.

No arguments.

#### `project.save`
*write.* Save the working project (the Save / Save as buttons). `name` omitted = save under the current name (an untitled project must be named); a different `name` = save-as and that name becomes the current project. Saving over ANOTHER existing project is refused unless `overwrite:true` (the MCP twin of the GUI's overwrite confirm). Writes dirty/new assets to the project's audio folder first. The ack re-reads the file it wrote. Destructive (replaces/overwrites state).

| argument | type | required | notes |
| --- | --- | --- | --- |
| `name` | string | no | project name (sanitized to a file stem; omit = current name) |
| `overwrite` | boolean | no | allow replacing a DIFFERENT existing project of that name (default false) |

#### `project.load`
*write.* Load a saved project (the Load button's Import) — REPLACES the current project's tracks, clips and (by default) every setup slice; save first if the current work matters. Address it by `name` (a project.list entry) or an absolute `path` to a .slooper file. `slices` optionally switches setup slices OFF (instruments | synth_setup | bindings | mixer | fx | drum | tempo — all default true; tracks, clips and assets always load). Plugin chains restore asynchronously — poll chain.list. Destructive (replaces/overwrites state).

| argument | type | required | notes |
| --- | --- | --- | --- |
| `name` | string | no | a project name from project.list |
| `path` | string | no | absolute path of a .slooper file (alternative to name) |
| `slices` | object | no | optional {instruments, synth_setup, bindings, mixer, fx, drum, tempo: bool} — false skips that setup slice |

### tempo.* — the tempo map (time sections)

A project's tempo map is one or more stepped **time sections**, each with its
own bpm and time signature, starting on a whole bar. Section 0 always starts
at bar 1 and is the one the top-bar bpm / beat boxes edit; the "+ time" button
and the ruler markers add and edit the rest. These tools ride the same seam,
so an edit lands in the grid, the engine, the metronome and the project save,
and each call is ONE undo step. `index` is 0-based; `bar` is the 1-based bar
number a section starts on. Out-of-range values are refused, never clamped.

#### `tempo.sections.list`
*read.* The project's tempo map: every time section in order — index (0-based), bar (1-based bar it starts on), bpm, beats (per bar), den (beat unit: 1|2|4|8|16), sub (metronome clicks per beat) — plus the count. A project with no added sections has exactly one (index 0). Read-only.

No arguments.

#### `tempo.sections.add`
*write.* Add a time section starting at the 1-based `bar` (>= 2: bar 1 belongs to section 0), through the '+ time' button's own seam. The new section inherits the section it splits; any of bpm / beats / den / sub given overrides that. Refused when a section already starts on that bar or the map is full (64 sections). One undo step. Echoes the observed post-change map.

| argument | type | required | notes |
| --- | --- | --- | --- |
| `bar` | integer | yes | 1-based bar the section starts on (2..=10000) |
| `beats` | integer | no | beats per bar 1..=16 (default: inherited) |
| `bpm` | integer | no | tempo 20..=300 (default: inherited) |
| `den` | integer | no | beat unit 1\|2\|4\|8\|16 (default: inherited) |
| `sub` | integer | no | metronome clicks per beat 1..=16 (default: inherited) |

#### `tempo.sections.set`
*write.* Edit one time section (the marker popover / top-bar boxes' seam): any subset of bpm / beats / den / sub, and `bar` to MOVE a section after the first to another 1-based bar (strictly between its neighbours). At least one field is required; section 0 cannot move. Validated before anything is applied. One undo step. Echoes the observed post-change map.

| argument | type | required | notes |
| --- | --- | --- | --- |
| `index` | integer | yes | 0-based section index (tempo.sections.list) |
| `bar` | integer | no | move the section to start on this 1-based bar (index >= 1 only) |
| `beats` | integer | no | beats per bar 1..=16 |
| `bpm` | integer | no | tempo 20..=300 |
| `den` | integer | no | beat unit 1\|2\|4\|8\|16 |
| `sub` | integer | no | metronome clicks per beat 1..=16 |

#### `tempo.sections.remove`
*write.* Remove time section `index` (>= 1; section 0 is permanent): the previous section extends over its bars. One undo step. Echoes the observed post-change map. Destructive (replaces/overwrites state).

| argument | type | required | notes |
| --- | --- | --- | --- |
| `index` | integer | yes | 0-based section index, >= 1 |

### clips.* — arrangement clips: list, move, split, delete, trim

Clips are addressed `(track, lane, index)` — all 0-based, `index` = the clip's position in the lane as `clips.list` returns it. **Addresses are table indices and shift**: a delete or split moves every later clip of the lane, and a lane/track move re-appends the clip at the end of the destination lane. So: every write re-validates its address against the live arrangement (`not_found` naming the real lane/clip counts), every ack returns the OBSERVED new row(s) — never an echo of the request — and each addressed write accepts optional stale guards `expect_asset` / `expect_pos` that refuse when the clip there is no longer the one you listed. Prefer `clips.delete`'s batch form (`clips: [...]`) over repeated single deletes. All writes go through the arrangement grid's own code (the S key, Delete key, edge-resize drag, vertical drag and the *Move to track* menu share their bodies with these tools) and honour the read-only latch. A track marked read-only refuses every clip write, and recording on it, with `wrong_kind`; its mixer and routing calls still work.

#### `clips.list`
*read.* The arrangement: per track and lane, every clip with its address (track, lane, index) and its asset, kind (audio | midi | automation), timeline position/length/end in samples, source trim (`cut` = source samples skipped at the start, `pre_pad` = silence prepended, `play_len` = bounded length or null = open to the source end), gain, fades, color and whether the clip is GUI-selected. Optional `track` / `lane` filters. Addresses are table indices — re-list after any write that names a shift. Read-only.

| argument | type | required | notes |
| --- | --- | --- | --- |
| `lane` | integer | no | only this 0-based lane (needs track) |
| `track` | integer | no | only this 0-based track |

#### `clips.move`
*write.* Move one clip through the grid's own seams: a new start (`position` | `seconds` | `bar`), another lane (`to_lane`) and/or another track (`to_track`). All inputs validated BEFORE any is applied. Overlaps are allowed (additive; same-lane overlaps crossfade). A lane/track move re-appends the clip at the END of the destination lane, so the ack names its NEW address — and later clips of the source lane shift down by one. Echoes the observed row, its crossfades, and the status line.

| argument | type | required | notes |
| --- | --- | --- | --- |
| `bar` | integer | no | new clip start = the start of this 1-based bar (alternative to position) |
| `expect_asset` | integer | no | optional stale guard: refuse unless the clip there still places this asset id |
| `expect_pos` | integer | no | optional stale guard: refuse unless the clip there still starts at this sample |
| `index` | integer | yes | 0-based clip index within the lane, as clips.list returned it — SHIFTS after a delete/split/move |
| `lane` | integer | yes | 0-based lane index within the track (0 = the track itself, 1.. = child lanes) |
| `position` | integer | no | new clip start in engine samples (>= 0) |
| `seconds` | number | no | new clip start in seconds (alternative to position) |
| `to_lane` | integer | no | destination lane: 0..lane-count of the destination track; == lane count appends a NEW child lane ('new child lane'). Default = keep the lane slot |
| `to_track` | integer | no | move the clip to this 0-based track (the 'Move to track' menu / vertical drag) |
| `track` | integer | yes | 0-based track index (clips.list) |

#### `clips.split`
*write.* Split one clip in two at a timeline sample (the S key's body, v120 semantics): the left half keeps the clip's index and its fade-in, the right half is inserted at index+1 (every later clip of the lane shifts by one) and keeps the fade-out. Works on audio and MIDI clips. Refused when the cut is not strictly inside the clip. The ack names BOTH halves' observed rows. Clears the GUI selection (its ids shift).

| argument | type | required | notes |
| --- | --- | --- | --- |
| `bar` | integer | no | cut at the start of this 1-based bar (alternative to position) |
| `expect_asset` | integer | no | optional stale guard: refuse unless the clip there still places this asset id |
| `expect_pos` | integer | no | optional stale guard: refuse unless the clip there still starts at this sample |
| `index` | integer | yes | 0-based clip index within the lane, as clips.list returned it — SHIFTS after a delete/split/move |
| `lane` | integer | yes | 0-based lane index within the track (0 = the track itself, 1.. = child lanes) |
| `position` | integer | no | cut point in engine samples; must lie STRICTLY inside the clip (default = the playhead, the S key's rule) |
| `seconds` | number | no | cut point in seconds (alternative to position) |
| `track` | integer | yes | 0-based track index (clips.list) |

#### `clips.delete`
*write.* Remove clips from the arrangement (the Delete key's body; the assets STAY in the rack). One clip by flat `track`/`lane`/`index`, or several via `clips` — all validated first, then removed against one consistent listing (a bad or stale address removes NOTHING). Later clips of each lane shift down; the ack returns the affected lanes' fresh rows. Clears the GUI selection. Destructive (replaces/overwrites state).

| argument | type | required | notes |
| --- | --- | --- | --- |
| `clips` | array | no | batch form: several addresses {track, lane, index[, expect_asset, expect_pos]} resolved against the SAME listing and removed together (use this instead of N calls — single deletes shift indices). Alternative to the flat track/lane/index |
| `expect_asset` | integer | no | optional stale guard: refuse unless the clip there still places this asset id |
| `expect_pos` | integer | no | optional stale guard: refuse unless the clip there still starts at this sample |
| `index` | integer | no | 0-based clip index within the lane, as clips.list returned it — SHIFTS after a delete/split/move |
| `lane` | integer | no | 0-based lane index within the track (0 = the track itself, 1.. = child lanes) |
| `track` | integer | no | 0-based track index (clips.list) |

#### `clips.trim`
*write.* Trim one clip's edges through the edge-resize drag's own math: `start` (new left edge) and/or `end` (new right edge), absolute timeline samples, at least one. An audio or MIDI asset is never touched. `end` past the end of an automation clip's curve makes the curve longer, unless the clip already repeats it. The index does not change. Edges the grid would clamp (e.g. a MIDI clip's left edge past its source origin) are clamped identically and the ack says `clamped`. Echoes the observed row.

| argument | type | required | notes |
| --- | --- | --- | --- |
| `end` | integer | no | new RIGHT edge: absolute timeline sample (play_len; past the source end pads silence — the right-edge drag) |
| `expect_asset` | integer | no | optional stale guard: refuse unless the clip there still places this asset id |
| `expect_pos` | integer | no | optional stale guard: refuse unless the clip there still starts at this sample |
| `index` | integer | yes | 0-based clip index within the lane, as clips.list returned it — SHIFTS after a delete/split/move |
| `lane` | integer | yes | 0-based lane index within the track (0 = the track itself, 1.. = child lanes) |
| `start` | integer | no | new LEFT edge: absolute timeline sample (moves pos, eats/reveals source via cut, or prepends silence via pre_pad — the left-edge drag). MIDI/automation clips cannot reach left of their own source start |
| `track` | integer | yes | 0-based track index (clips.list) |

> **Track add / remove / rename are not tools:** there is no GUI seam to mirror. The track count is the persisted setting `n_tracks` (change it with `settings.set`), and tracks carry no names — the UI paints *Track N*. A new child lane is made by moving a clip to `to_lane` = the destination's lane count (`clips.move`). Lane removal is hand-only for now.

### export.* — render audio to disk

Rendering is **asynchronous**: `export.render` validates everything, starts the same worker the EXPORT window's *Export* button starts, and answers at once with `state: "rendering"` and a job id. Poll `export.status` until `state` is `done` (`ok`, the worker's result line — what, where, how long — and, for a single file, the observed size in bytes). One render at a time: a second `export.render` while one runs is `busy`. Existing destination files are refused unless `overwrite:true`. An export started from the GUI shows up in `export.status` too (one seam).

#### `export.render`
*write.* Render audio to disk through the EXPORT window's own seam. `scope`: “whole” (default — every sounding track, lanes, mixer, effects and the master chain, one file), “track” (needs `track`, 0-based: that track alone, no master chain), “tracks” (every track that has clips, ONE FILE EACH named track-<N>.<ext> in the folder `path`), “selection” (needs `clips`: [{track,lane,index}] addresses from clips.list — the grid selection becomes exactly them). `format`: wav (default) | flac | mp3 | ogg (mp3/ogg need ffmpeg on PATH). `path`: destination file (the extension is added/corrected for the format) or, for scope tracks, the folder; omitted = the project's folder under the projects dir. ASYNC: returns immediately with state “rendering” and a job id — poll export.status for the result. Refuses an existing destination unless `overwrite:true`, and refuses while another render runs (busy).

| argument | type | required | notes |
| --- | --- | --- | --- |
| `clips` | array | no | scope=selection: clip addresses (clips.list) to render; replaces the grid selection |
| `format` | string | no | output format (default wav) (wav \| flac \| mp3 \| ogg) |
| `overwrite` | boolean | no | allow replacing existing destination file(s) (default false) |
| `path` | string | no | destination file, or the destination FOLDER for scope=tracks |
| `scope` | string | no | what to render (default whole) (whole \| track \| tracks \| selection) |
| `track` | integer | no | 0-based track for scope=track (also becomes the GUI's selected track, like the Track N radio) |

#### `export.status`
*read.* Poll the newest export job: state idle (nothing started yet) | rendering | done. `done` carries `ok`, the worker's own result line (what / where / how long, or the error) and, for a single-file export, the observed file size in bytes. The job id grows with every export (GUI button or export.render), so compare it with the id export.render returned. Read-only.

No arguments.

### automation.* — automation lanes and write-automation

A lane is a `.slauto` asset (target + length + nodes) placed on a track as a clip; move / split / trim / delete the clip with `clips.*`, drop the asset with `assets.remove`. Node value `v` is in the target's native unit (volume 0..2 linear, gain 0..3.162 linear, pan -1..1, mute 0..1, tempo 20..300 bpm, plugin params normalized 0..1 — for script effects/synths the host maps 0..1 linearly onto each param's declared min..max at the write seam, so node 1.0 = the declared max; `plugin.param.set` is the native-unit setter) — out-of-range is refused, not clamped. `automation.write` and `automation.record` run the automation manager's own save / strip bodies.

#### `automation.list`
*read.* Every automation asset (`.slauto` lane): id, name, target id + human label, length, node count and WHERE it is placed (clip addresses track/lane/index/position). Also the write-automation recorders: which tracks are armed and how many controls each has captured so far. Read-only.

No arguments.

#### `automation.get`
*read.* One automation asset in full: target, length, and every node {t samples, v native unit, c curvature} plus the unit range of its target and its clip placements. Read-only.

| argument | type | required | notes |
| --- | --- | --- | --- |
| `asset` | integer | yes | automation asset id (automation.list) |

#### `automation.write`
*write.* Write an automation curve through the manager's own save bodies. With `asset`: OVERWRITE that automation asset in place (curve + its .slauto file; `target` optional, defaults to the asset's own). A curve from a library folder becomes this project's own asset and the library file stays as it is; the ack's `file` is null until the project is saved. Without: create a NEW asset (`name`, `target` and `track` required) and place it as a clip on `track` at `position` | `seconds` | `bar` (default: the playhead, snapped). `nodes`: [{t samples, v native unit, c curvature -1..1 optional}] (>= 2, strictly increasing t within 0..length). `target`: track.vol | track.gain | track.pan | track.mute | master.vol | master.tempo | synth:<param> | fx:<row>:<param>. On Granular's grain, density, spray, pitch, scatter and scan, synth:<param> spans the older, smaller range; add `:full` (synth:<param>:full) for all of it (logarithmic for grain, density and spray). Node values must sit inside the target's range (vol 0..2, gain 0..3.162, pan -1..1, mute 0..1, tempo 20..300, plugin params 0..1). Length: `len_samples` | `len_seconds` | `len_bars`. Everything is validated BEFORE anything is written; the ack is the asset re-read from the table.

| argument | type | required | notes |
| --- | --- | --- | --- |
| `asset` | integer | no | overwrite this automation asset (omit to create a new one) |
| `bar` | integer | no | new clip start = this 1-based bar (alternative to position) |
| `len_bars` | number | no | curve length in bars of the metronome grid (alternative) |
| `len_samples` | integer | no | curve length in samples |
| `len_seconds` | number | no | curve length in seconds (alternative) |
| `name` | string | no | new asset name (file stem; required when creating) |
| `nodes` | array | yes | curve nodes, t strictly increasing |
| `position` | integer | no | new clip start in samples (default: playhead, snapped) |
| `seconds` | number | no | new clip start in seconds (alternative to position) |
| `target` | string | no | automation target id (required when creating) |
| `track` | integer | no | 0-based track the new clip is placed on (required when creating) |

#### `automation.record`
*write.* Arm / stop write-automation recording on one track (the strip's `auto` source: set `armed` true | false). Arming starts the transport; every core mixer control moved while armed (mixer.set vol / gain / pan / mute, the master controls, GUI) is captured, and STOPPING bounces each moved control into its own automation asset + clip at the take's start — the ack names the new asset ids. Set semantics: arming an armed track or stopping an idle one is a no-op that says so. Stopping leaves the transport running (transport.set to stop it).

| argument | type | required | notes |
| --- | --- | --- | --- |
| `armed` | boolean | yes | true = arm (starts the transport), false = stop + bounce |
| `track` | integer | yes | 0-based track |

### bindings.* — the MIDI-bindings table

Rows are addressed by **slot** — the index in the action table, which is position-persistent (actions are only ever appended), so a slot is a stable id. `bindings.set` is the MIDI-learn commit without the learning: it runs the learn arm's own body (store, drop the knob calibration, persist, republish the realtime bound-message set, echo). Several actions may share one message (as in the GUI); the ack lists them as `also_fires`.

#### `bindings.list`
*read.* The MIDI-bindings table (Settings → MIDI BINDINGS): one row per bindable action with its `slot` (the stable index in the action table — the id bindings.set / bindings.remove take), the action label, whether it is `continuous` (a knob action that owns its whole message axis) and its binding {type NOTE|CC|PC, channel 1..16, number 0..127, label} or null. Optional `bound_only:true` lists just the bound rows. Read-only.

| argument | type | required | notes |
| --- | --- | --- | --- |
| `bound_only` | boolean | no | only rows that currently have a binding |

#### `bindings.set`
*write.* Bind a controller message to an action slot — the MIDI-learn commit without the learning: `slot` (bindings.list), `type` NOTE | CC | PC, `channel` 1..16, `number` 0..127 (note / controller / program). Replaces the slot's previous binding and its knob calibration, persists to the config, republishes the realtime bound-message set. The ack is the row re-read from the table plus `also_fires`: other slots that share the same message (allowed, as in the GUI).

| argument | type | required | notes |
| --- | --- | --- | --- |
| `channel` | integer | yes | MIDI channel 1..16 |
| `number` | integer | yes | note / controller / program number 0..127 |
| `slot` | integer | yes | action slot (bindings.list) |
| `type` | string | yes | message kind (NOTE \| CC \| PC) |

#### `bindings.remove`
*write.* Clear the MIDI binding of one action slot (the table cell's Delete). A slot that has no binding is a no-op that says so. Persists to the config; the ack is the row re-read from the table. Destructive (replaces/overwrites state).

| argument | type | required | notes |
| --- | --- | --- | --- |
| `slot` | integer | yes | action slot (bindings.list) |

> **Not yet reachable over MCP:** child-lane removal. There is no
> `project.new` because the GUI has no *New* button to mirror, and no track
> add / remove / rename (see `clips.*`).


### backend.* — audio health

#### `backend.stats`
*read.* Live audio backend health: cumulative xrun and MIDI-drop counts since start (a window count = the delta between two reads), served-block count (0 = the backend is not running), sample rate, current block size (frames + the quantum budget in ms), and the DSP/RT load: last + peak served-block render time in ms and as percent of that budget (peak is since start). Read-only.

No arguments.

The response carries `xruns`, `midi_drops`, `blocks`, `sample_rate`, `block_frames`, `block_ms`, `dsp_last_ms`, `dsp_peak_ms`, `dsp_last_load_pct`, `dsp_peak_load_pct`. A perf sweep can assert e.g. "0 xruns over N minutes of heavy play" by reading the counter before and after the window; `blocks` advancing between two reads proves the RT thread is actually serving.

## Troubleshooting

| symptom | meaning / fix |
| --- | --- |
| bridge prints `no usable endpoint file` | slooper isn't running with MCP on — enable it in Settings ▸ AUTOMATION, then the bridge picks the file up per request. |
| `401 Unauthorized` | the token rotated (every server start mints a new one). The bridge re-reads automatically; direct HTTP clients must re-read `mcp-endpoint.json`. |
| status line `MCP could not start on port N` | another program holds the port — pick a different number or leave `0`. |
| `-32001` / `-32002` | the app's frame loop is backed up (heavy render, a modal editor). The app is not dead; retry shortly. |
| `405 Method Not Allowed` | wrong verb or path — it is `POST /mcp` only. |
| write refused with `-32003` | the read-only latch is ticked in Settings ▸ AUTOMATION. |

## See also

- [docs/SCRIPTING.md](SCRIPTING.md) — `.slscript` automation over these same tools, with an agent prompt skeleton.
- [docs/MCP-DESIGN.md](MCP-DESIGN.md) — the internal architecture and its
  decision list (transport, threading, threat model).
- [docs/AGENT-GUIDE.md](AGENT-GUIDE.md) — the code-level map of the repo.
- This reference is derived from the live tool registry
  (`cargo run --example mcp_tool_dump`); the pin
  `mcp_docs_cover_live_tool_table` fails CI if a shipped tool ever has no
  section here.
