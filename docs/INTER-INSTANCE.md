# Inter-instance routing graph — design (IGRAPH-0)

> **Changed since this was written** (the text below is the design record):
>
> - The graph lists every visible JACK client as a device column, connected or not.
> - A stale snapshot is marked **STALE** and **Refresh** stays enabled.
> - The Windows (WASAPI) view has no **Refresh** button; it updates on device changes while open.

Status: **DESIGN** — no product code in this doc's PR. Filed by feature-creator
2026-12-08 from card `t_d39f0571`, quoting the user verbatim:

> *"Since slooper should be lightweight enough to run multiple instances
> simultaneously, have the program detect when other slooper instances are
> detected running at the same time. When the user looks to adjust
> input/output devices, they should see a button at the top of the selection
> (above inputs) which pops up a new subwindow. This subwindow should be a
> graphical representation of the inputs/outputs each slooper instance is
> sending to one another, which track they should be input into, which
> track(s) are output, etc. Make this work with Linux Pipewire/JACK first,
> then attempt to adapt to Windows."*

This doc settles the open questions and gates the three follow-up cards
(§ 11): **IGRAPH-1** (Linux reader + instance registry, `t_e8ac217a`),
**IGRAPH-2** (button + subwindow, `t_96fc12ea`, ui-designer), **IGRAPH-3**
(Windows strategy, `t_d73a6666`). Terms: **instance** = one running slooper
process; **sibling** = another instance on the same machine; **server** = the
audio server the instance talks to (pipewire-jack or JACK2 on Linux; WASAPI
or native JACK on Windows); **edge** = one server-level port connection.
Every decision is stated as a law ("MUST / never / exactly") so the
downstream cards implement rather than re-decide.

## 1. Today (grounding — anchors verified against staging @ 2fb1c3f, 2026-12-08)

- The Linux audio backend IS the JACK client API shim (`src/audio/jack.rs:1`
  "JACK / PipeWire-JACK audio backend shim"), so ONE implementation covers
  both JACK2 and pipewire-jack. Windows: `src/audio/wasapi.rs` (shared-mode
  WASAPI) plus the optional native-JACK mode of W12f; the active backend is
  resolved by `resolve_backend` (`src/audio/mod.rs:760-765`: env > config >
  auto, auto = JACK iff libjack was discovered) and can hot-swap (W12g).
- Instance identity today: `CLIENT_NAME = "slooper"` (`src/audio/jack.rs:23`).
  On a name collision the SERVER renames the client
  (`ClientStatus::NAME_NOT_UNIQUE` branch, `src/audio/jack.rs:210-212` — the
  assigned name is already logged). There is NO single-instance lock:
  multiple instances already run side by side.
- The v216 law already anticipates renamed siblings: `is_self_output_port`
  is keyed to THIS client's live name, so `slooper-1:out0`-style ports of
  another instance are legitimate external inputs (`src/audio/mod.rs:896-912`,
  call sites `src/audio/jack.rs:378`, `:734-737`).
- Port pool: fixed slots `in0..in15` / `out0..out15` + one `midi_in`,
  registered at startup (`src/audio/jack.rs:220/229/240`;
  `MAX_SLOTS = 16`, `src/audio/mod.rs:57`). Slot-major naming for the
  take-fan-out labels: `src/audio/jack.rs:727` (v172).
- **Slot semantics (the "which track" question, decided by the engine):**
  - `out{i}` ports ALL carry the master mix: "the stereo mix is computed
    once per sample and written to every enabled slot according to its
    routing" (`src/audio/mod.rs:7612-7614`; per-slot L/R bits,
    `mask_out_l/r`). There is no per-track output wire.
  - `in{i}` ports are a capture pool with NO track binding: a record arm
    captures EVERY ticked slot into the fan table (`src/audio/mod.rs:1126-1150`
    v172 comment; `ship_take` ships one take per ticked slot,
    `src/audio/mod.rs:3457+`). Slot order = the Apply selection sorted for
    determinism (`src/ui.rs:40259-40260`) then mapped slot-by-index by
    `apply_layout` (`src/audio/jack.rs:332`, `:350-355`).
  - `midi_in`: `rescan_midi_sources` auto-connects EVERY remote MIDI source
    into it (`src/audio/jack.rs:498-540`) — MIDI edges are therefore
    always-on by design.
- Port enumeration for the settings UI: `enumerate_visible_ports`
  (`src/audio/jack.rs:545-575`) via the jack crate's `Client::ports()`
  (→ `jack_get_ports`), filtered to other clients and minus disabled-device
  clients (`hidden_clients_cached`, 2 s cache, `src/audio/jack.rs:579-601`;
  `src/ports.rs:87-134` shells out to `pw-cli`).
- Refresh plumbing (the pattern this feature mirrors): the JACK
  `NotificationHandler` (`src/audio/jack.rs:875-899`) only flags
  `ports_dirty` (v224 coalescing law — "latest-wins, one full list"); the
  manager idle tick drains the flag into ONE `Evt::Ports`
  (`src/audio/jack.rs:834`, `send_ports` at `:486-489`); the UI mirrors it
  into `avail_in`/`avail_out` (`src/ui.rs:23880-23882`).
- UI placement anchor: the settings AUDIO PORTS section renders
  `port_list(ui, "INPUTS", ...)` at `src/ui.rs:40246` (section header at
  `:40242`). The section is the LAST settings section — below the fold at
  the 1440×853 test viewport (pin comment, `src/ui.rs:53404`).
- Subwindow idiom: `egui::Window::new(...).open(&mut open)` with explicit
  id/default size/min sizes — e.g. `src/ui.rs:5553-5560` (params),
  `:12240-12262` (master out, with the dyn-rect carry).
- Out-of-band IPC precedent: the MCP discovery file
  `<data_dir>/mcp-endpoint.json` — atomic tmp+rename write, pid + version
  inside, 0600 on unix, chained single-component `join` (the W14
  mixed-separator trap is documented right there, `src/mcp/bridge.rs:24-60`;
  `crate::paths::data_dir()` at `src/paths.rs:114`).
- Vendoring precedent: `[patch.crates-io] winit = { path = "vendor/winit" }`
  (`Cargo.toml:115-122`; `vendor/` also carries clap-headers, vst2,
  vst3-host) — a vendored-crate patch is an established, accepted move IF
  needed. (This design does NOT need it — § 7.)

## 2. Spike results (live pipewire-jack 1.6.11 on HunterPC, 2026-12-08)

Throwaway C probes against the RUNNING server (`/usr/lib/libjack.so.0`,
pipewire-jack 1.6.11), scratch `igraph-spike/*.c`; all clients/links died
with the probes, nothing left behind. These results drive § 5–§ 8:

1. **Remote-port graph reads WORK.** `jack_get_ports(NULL, NULL, 0)`
   enumerates every client's ports (30+ ports across M Series, Easy
   Effects, Midi-Bridge, ...); `jack_port_by_name` on a REMOTE port +
   `jack_port_get_connections` returns the real links (probe patched
   `igraph_b:out0 → igraph_a:in0`; both endpoints reported it); port flags
   resolve remotely too. The high-level jack 0.13.5 crate already wraps
   this: `Port::get_connections()` (`port_impl.rs:325-330`, documented
   "Not realtime safe").
2. **`jack_get_client_pid` returns real pids under pipewire-jack**
   (probe client → its actual pid; a foreign client → pid 1665, the
   wireplumber/pipewire family). It is a WEAK symbol in jack-sys
   (loaded with `.ok()` → `Option`, generated `functions.rs:275/1073`),
   exported by pipewire-jack's lib (nm-verified).
3. **Duplicate client names get a server-chosen suffix, NOT `_1`.**
   Three `igtwin` clients in one process came back `igtwin`, `igtwin-115`,
   `igtwin-132` (status `0x4` = NameNotUnique). The card's "slooper,
   slooper_1, ..." claim is wrong for pipewire-jack — the suffix is
   unpredictable, which is exactly why identity MUST NOT be parsed from
   the name (§ 5).
4. **JACK metadata is a clean cross-process instance marker.** A writer
   setting `jack_set_property` on its client uuid (`https://slooper.app/ns#instance`
   = `"pid=...;v=..."`) is readable by a second client via
   `jack_get_uuid_for_client_name` + `jack_get_property` (rc=0, value
   exact); a foreign client returns rc=-1; port-level properties work too.
   `jack_set_property`/`jack_get_property`/`jack_get_properties`/
   `jack_client_get_uuid` are ALL already in the jack-sys whitelist.
   Metadata is server-side per client uuid → it dies with the client
   (no stale-marker problem).
5. **The port-connect callback fires for links made by OTHER clients.**
   A watcher with `jack_set_port_connect_callback` saw connect/disconnect
   events for links created and removed by a separate process — the
   watcher counted 2 connects + 2 disconnects, and one of the links was
   between the OTHER client's own two ports (touching nothing of the
   watcher's), so third-party link edits DO notify on pipewire-jack.
   JACK2's behavior is not verified on this host (no jackd), which is why
   § 8 keeps polling as the source of truth.
6. **CORRECTION to the card's API premise.** `jack_get_clients`,
   `jack_get_client_info`, `jack_get_all_connection_ids`,
   `jack_get_connection_info`, `jack_get_port_info`, `jack_get_port_list`
   are NOT available: pipewire-jack's libjack.so.0 does not export them
   (nm -D: 168 `jack_*` symbols, none of these), its jack.h does not
   declare them, and jack-sys 0.5.1's curated `FUNCTIONS` whitelist
   (build.rs, 143 symbols) does not include them either. A reader built
   on those calls would dlopen-fail on the dominant Linux server. The
   card also suggested `request_monitor_by_name` for live updates — that
   is the CAN_MONITOR audio-loopback API (`jack-0.13.5
   client_impl.rs:434-438`), not a graph monitor; it is irrelevant here.

## 3. Goal and non-goals

**Goal:** detect sibling instances; a button above the INPUTS list opens a
subwindow showing the server-level patch graph between instances' ports,
with honest labels for what each port carries; Linux (pipewire-jack /
JACK2) first, Windows best-effort.

**Non-goals (v1):**
- NO graph editing (no disconnect/reconnect from the window — patching
  keeps its established homes: qpwgraph / jack_patchbay / slooper's own
  Apply Selection).
- NO per-track cross-instance routing (that is Reading B in § 4 — a new
  engine feature, flagged, not designed here).
- NO changes to port names, the slot pool, or the Apply flow.
- NO PipeWire-native reader (pw-dump) as the primary path (§ 7 keeps it as
  the documented fallback only).

## 4. Reading check (card decision 3)

**Reading A (chosen):** the user's "graphical representation of the
inputs/outputs each slooper instance is sending to one another" = the
SERVER-LEVEL patch graph between instances' in/out slot ports — a
patchbay-style view filtered to slooper clients, with external clients
shown as edge endpoints. This is fully supported by the existing engine
(§ 2 spike 1) and by the user's own framing ("when the user looks to
adjust input/output devices").

**The "which track" phrase.** The engine has NO fixed slot↔track mapping
(§ 1): every `out{i}` carries the master mix, `in{i}` slots are a capture
pool any armed track can fan from. So the graph CANNOT honestly draw
"instance A track 3 → instance B track 5" — no such wire exists. What it
CAN and MUST show (§ 6.4, § 9): the slot-level patch + a legend stating
the pool semantics, so the user learns the real workflow — *route the
track to MASTER in the source instance (mixer routing,
docs/MIXER-ROUTING.md), then patch that instance's out-slot into the
destination instance's in-slot; on the record side, the destination
instance's armed track fans the ticked in-slots into takes.*

**Reading B (flagged for operator confirmation, NOT designed here):**
per-track cross-instance sends as a first-class feature (track N of A
feeds track M of B through one patch). That is a new engine capability
(cross-instance track addressing, new wires in the slot pool), materially
different from a view. Per the card's instruction this is stated and
flagged rather than guessed: if the operator wants Reading B, the IGRAPH
series must be re-scoped BEFORE IGRAPH-1 ships.

## 5. Instance identity + detection (card decision 1)

**Law 5.1 — keep the server's auto-rename; never adopt explicit
per-instance client names.** Port strings are user-visible everywhere
(saved port selections in configs, `applied:` readouts, pins, docs), and
the rename path already works (v216 law, § 1). The spike-3 finding makes
this decisive: the suffix is server-chosen and unpredictable
(`slooper-115`), so name PARSING can never be the identity mechanism.
What changes vs today: nothing user-visible; the graph labels nodes by
their assigned client name.

**Law 5.2 — the instance registry.** Every instance writes
`<data_dir>/instances/<pid>.json` (chained single-component `join`s — the
W14 trap, `bridge.rs:26-29` precedent) with
`{pid, name (the ASSIGNED client name after the rename), backend
("jack"|"wasapi"), version, started_at_ms}`. Atomic tmp+rename write,
0600 on unix — the `write_endpoint` pattern verbatim
(`src/mcp/bridge.rs:36-60`). Written once the client is activated
(`src/audio/jack.rs:206-212` for JACK; the WASAPI run entry for
Windows, § 10). Swept at startup AND at every registry read: an entry
whose pid is dead is deleted.

**Law 5.3 — liveness probes.** Linux: `/proc/<pid>` existence + the
starttime field of `/proc/<pid>/stat` compared against `started_at_ms`
(PID-reuse guard; if starttime is unreadable, treat the entry as alive
and log — never crash the UI over a probe). Windows: `OpenProcess` +
`GetExitCodeProcess == STILL_ACTIVE` + creation-time comparison (the
`windows` crate already ships `Win32_Foundation`/`Win32_System_Com`;
IGRAPH-3 adds the threading feature it needs). A registry entry survives
only if its probe says the process is alive AND (JACK case) its recorded
name matches a live client.

**Law 5.4 — the JACK metadata marker (second identity, server-visible).**
On activation every JACK instance ALSO sets the client-uuid property
`https://slooper.app/ns#instance` = `"pid=<pid>;v=<version>"` (spike 4 —
whitelisted calls, manager thread, dies with the client automatically).
Detection law: a JACK client is a slooper instance iff its name matches a
live registry entry OR its uuid carries the marker. The registry is the
primary source (it works without a server — the WASAPI case — and carries
the version/backend); the marker covers the edges the registry cannot
(a sibling launched by ANOTHER user, where `data_dir` differs: the marker
is still visible on the server).

**Law 5.5 — stale/dead handling.** A registry entry with a dead pid is
swept (§ 5.2). A client whose marker/name vanishes from the server simply
disappears from the next graph read (the snapshot is rebuilt whole, § 6).
No tombstones, no "recently seen" state in v1 — the graph shows what IS.

**Law 5.6 — classification.** Node kinds: `Self` (this instance),
`Sibling` (registry/marker-verified slooper, not self), `External` (any
other client with at least one edge into the slooper neighborhood). A
client NAMED like a slooper but failing both identity checks is
`External` (the `sloppertv:out0` case the v216 comment already names,
`src/audio/mod.rs:896-897`) — never silently promoted.

## 6. Graph data model (card decision 2)

New module `src/igraph.rs`: the model + a PURE snapshot builder (fixture
edge lists in, snapshot out — unit-testable without a server) + the
reader entry point called from the JACK manager loop (§ 8). The jack-API
calls themselves stay in `src/audio/jack.rs` next to `send_ports` (same
thread, same handle family).

```rust
pub enum NodeKind { Self_, Sibling, External }
pub struct GraphNode {
    pub client: String,          // assigned JACK client name ("slooper-115")
    pub pid: Option<u32>,        // registry/marker, or jack_get_client_pid
    pub kind: NodeKind,
    pub version: Option<String>, // registry only
    pub backend: Option<String>, // registry only ("jack"|"wasapi")
}
pub struct GraphPort { pub node: usize, pub short: String } // "in3"|"out0"|"midi_in"
pub enum EdgeKind { Audio, Midi }
pub struct GraphEdge { pub src: GraphPort, pub dst: GraphPort, pub kind: EdgeKind }
pub struct GraphSnapshot {
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<GraphEdge>,
    pub self_client: String,
    pub taken_at_ms: u64,
}
```

**Law 6.1 — edge derivation.** Enumerate the ports of every slooper-node
client (self + siblings, `Client::ports()` per client, both directions);
for each, `port_by_name` + `get_connections` (spike 1 — works on remote
ports); an edge is (output-side port, input-side port) with direction from
port flags (`Port::flags()`, `port_impl.rs:99`); dedupe by
(client, port) pair. External clients enter the graph ONLY as edge
endpoints (their full port name is the label; no port enumeration for
them — cost budget, § 8).

**Law 6.2 — visibility.** The graph applies the SAME hidden-clients law
as the port list (`enumerate_visible_ports`, `src/audio/jack.rs:545`):
ports of disabled-device clients never appear, so the graph can never show
a wire the settings UI refuses to list.

**Law 6.3 — MIDI edges.** An edge touching a port whose short name is
`midi_in` (or whose remote endpoint type is `midi`) is `EdgeKind::Midi`.
Because `rescan_midi_sources` auto-connects EVERY MIDI source
(`src/audio/jack.rs:498-540`), MIDI edges are always-on server state:
they render as a distinct dimmed/dashed layer behind a toggle that
DEFAULTS OFF (operator flag § 13.2 — flipping the default is a one-line
change, not a redesign).

**Law 6.4 — track labels are NODE-level, never slot-level.** The UI must
never render "in3 = track 4". Each node header carries the identity
facts (§ 5) and the window carries the legend: *outputs carry the
instance's master mix (L/R per slot) · inputs are the capture pool (armed
tracks fan the ticked slots into takes) · to send a specific track to
another instance, route it to master in the source instance.* Anchors:
`src/audio/mod.rs:7612-7614` (master mix to every out slot),
`src/audio/mod.rs:1126-1150` (fan pool), `src/audio/mod.rs:3457+`
(one take per ticked slot).

**Law 6.5 — transport.** `GraphSnapshot` travels to the UI as
`Evt::Graph(GraphSnapshot)` through the existing Cmd/Evt channel
(the `Evt::Ports` family, `src/ui.rs:23880`); the UI mirrors it into an
`App` field. The reader runs on the MANAGER thread only —
`Port::get_connections` is documented "Not realtime safe"
(`port_impl.rs:324`) and every call here is server IPC. The RT thread
never sees this feature (engine hard rule: RT callback allocates nothing).

## 7. Linux read path — DECIDED (card decision: the JACK-API primary path)

**Correction first (spike 6):** the card's premise — "jack-sys 0.5.1
exposes the full C API: jack_get_clients / jack_get_all_connection_ids /
jack_get_connection_info / jack_get_port_info" — is false on two counts:
those symbols are not in jack-sys's 143-symbol whitelist, and
pipewire-jack's libjack.so.0 does not export them at all (nm -D). A
vendored jack-sys patch adding them would build fine and then
dlopen-fail on the dominant Linux server. **No vendoring; no new FFI.**

**Decision: the reader is built entirely from existing, proven
primitives** — the jack crate high-level API (`Client::ports`,
`port_by_name`, `Port::get_connections`/`flags`/`port_type`) plus the
jack-sys whitelist entries `jack_get_client_pid`, `jack_client_get_uuid`,
`jack_set_property`, `jack_get_property` (spikes 1/2/4 all exercised
exactly these against live pipewire-jack). One implementation therefore
covers pipewire-jack AND JACK2 (the port-level API is standard JACK2
surface; not re-verified on this host — no jackd2 binary here — but it is
the API slooper's whole backend already targets).

**Cost budget:** the read is O(slooper ports × 1 IPC call) — four
instances ≈ 4 × 33 = 132 `get_connections` calls ≈ single-digit
milliseconds on pipewire-jack's proxy IPC. No process spawns (contrast
the pw-dump/pw-cli pattern), no allocation on the RT thread, `jack_free`
on every returned array (whitelisted).

**Fallback (recorded, not chosen):** if IGRAPH-1's e2e re-verification
finds `get_connections` unusable on remote ports under some server build,
the documented alternative is a `pw-dump` reader following the
`src/ports.rs:87-134` shell-out precedent (links + node PIDs in one
spawn) — at the cost of a PipeWire-only feature cliff and a spawn per
refresh. That trade is why it is the fallback, not the plan.

## 8. Refresh strategy (card decision 4)

**Law 8.1 — reads happen only while the window is open.** Closed window =
zero graph reads, zero registry touches beyond the startup sweep. (The
port list keeps its existing v224 cadence untouched.)

**Law 8.2 — cadence.** While open, the manager re-reads the graph at most
once per second, triggered by: window open (immediate first read), a
`ports_dirty` drain (§ 1 plumbing — registration changes), ≥1 s elapsed
since the last read (the safety net for servers whose link notifications
are unverified or missing — JACK2 here, § 2 spike 5), or the window's Refresh button. The 1 s cap keeps a
registration storm from turning into an IPC flood — the same coalescing
spirit as v224.

**Law 8.3 — event hook (optional enhancement, non-normative).**
`jack_set_port_connect_callback` (whitelisted; the jack crate's
`NotificationHandler::ports_connected` default no-op exists at
`callbacks.rs:55`, and slooper's `Notif` can override it) may flag
`ports_dirty` on link changes touching OWN ports (spike 5). Polling stays
the source of truth; the callback only shaves latency. Never block or
allocate in that callback (same law as the existing `Notif` handlers,
`src/audio/jack.rs:884-899`).

**Law 8.4 — no RT work, ever.** All reads + the registry sweep run on the
manager thread (the `send_ports` neighbourhood, `src/audio/jack.rs:834`).
The UI consumes `Evt::Graph` like any other event (`src/ui.rs:23880`).

## 9. UI contract (for IGRAPH-2; ui-design-doctrine applies in full)

**Law 9.1 — the button.** Above the INPUTS list inside the settings AUDIO
PORTS section — anchor `src/ui.rs:40242-40246` (section header →
`port_list(ui, "INPUTS", ...)`), i.e. exactly the user's "top of the
selection (above inputs)". ASCII label "Routing Graph" (kit button style,
small); the glyph law: scripted-pin labels stay ASCII/proven-covered
(U+2026 "…" is covered; arrows are not).

**Law 9.2 — the subwindow.** `egui::Window::new("Instance routing")` with
the family idiom: explicit `id`, `default_pos`, `default_width/height`,
`min_width/height`, `.open(&mut app.igraph_open)` (idiom anchors
`src/ui.rs:5553-5560`, `:12240-12262`). Explicit `default_size` is
mandatory — a window body's content-sizing contribution is MIN, not
desired (v44 law). Floating, non-modal: the user watches the graph WHILE
adjusting devices (that is the ask), so a modal/dialog is rejected and an
inline graph inside the filterable settings section is rejected (the
section's search/filter flow needs the space; the window idiom is the
app's established one for companion surfaces).

**Law 9.3 — layout.** One vertical column per slooper node, Self first
with the kit accent; column header = client name · pid · version · kind
chip. Rows = ports; DEFAULT filter shows only CONNECTED slots (a
"show all slots" toggle reveals the fixed 16+16+1 pool — the pool is
discoverable in the port list anyway). Edges painted with
`ui.painter()` curves between row rects; hover → tooltip with the full
port names ("slooper-115:out3 → slooper:in0"); MIDI edges dashed/dimmed
behind the § 6.3 toggle. External clients appear ONLY as dimmed edge
endpoint labels (Reading A's neighborhood view). No new dependencies —
egui painter primitives only.

**Law 9.3a — signal flows left to right (AMENDS 9.3; card `t_908518ec`,
v1063).** User, 2026-12-17, exact words: *"the routing graph should have its
inputs displayed to the left of all slooper instances, and outputs to the
right, to make it more clear to read and easy to adjust."* The "one vertical
column per node" rule of 9.3 is OVERRULED for the DEVICE group only, which
is no longer one block at the far right:
- Every node (instance or device) keeps INPUT ports on its LEFT edge and
  OUTPUT ports on its RIGHT edge (anchor + text alignment; unchanged).
- Instance columns sit in the middle, Self first (unchanged).
- A DEVICE column that is a SOURCE (more output ports than input ports:
  capture endpoints, MIDI keyboards) is placed LEFT of all slooper
  instances; every other device (SINK, or a mixed interface with
  inputs >= outputs) is placed RIGHT of all instances. Each group is
  separated from the instances by the usual seam (twice `COL_GAP`).
- Wires therefore run left to right for the normal chain
  source -> instance(s) -> sink; stubs, tooltips, legend, the MIDI toggle
  and the connected / all-slots filters are unchanged. No new geometry
  constants. Pins: `v1063_igraph_*`.

**Law 9.4 — read-only.** No disconnect/reconnect actions in v1 (§ 3).
Edge clicks do nothing beyond hover info; if the operator later wants
editing, it is a new card.

**Law 9.5 — states.** Empty graph: "No other slooper instances detected
on this server" + the hint line (start one / check the server). WASAPI
degraded view: § 10's copy. Server dead (`server_dead` flag already
exists, `src/audio/jack.rs:875-882`): the window shows the last snapshot
with a stale marker + the Refresh button disabled.

**Law 9.6 — doctrine compliance (cite, don't re-derive).** kit tokens are
the single source (doctrine law 7); any new color/geometry constant goes
into the `design_audit.rs` roster WITH justification (law 9; run `cargo
test design_audit`); the user-visible change ships its `vNN_igraph_*`
pin IN THE SAME COMMIT (law 10 + the mirror rule). Pin-authoring traps
that apply: the AUDIO PORTS section is below the fold at 1440×853 —
probe/click through the tall viewport (pin comment `src/ui.rs:53404`);
never mix `frame()` clicks with `galley_centers` reads (v50 trap (a));
explicit-id salting for per-row responses (v50 trap (c)); `design_audit`
tripwires `COLOR_BASE`/`GEOM_BASE` literals.

## 10. Windows strategy (card decision 5)

**Two branches, by the ACTIVE backend (`resolve_backend`,
`src/audio/mod.rs:760-765`; W12f/W12g hot-swap makes the branch dynamic):**

1. **WASAPI (the default Windows reality).** WASAPI shared mode mixes at
   the OS endpoint level — there is NO server-side client graph, so
   "which instance feeds which" is not observable (the card's anchor is
   correct here; `src/audio/wasapi.rs:1-45` design notes confirm the
   endpoint model). Detection = the § 5 registry files alone (same module,
   same format; `backend: "wasapi"`). The window MUST show the honest
   degraded view: the sibling list (name · pid · version) + copy along the
   lines of *"WASAPI shared mode mixes at the OS level — there is no patch
   graph between instances. To route audio between slooper instances,
   create a virtual-cable endpoint and patch it in the port list above; it
   appears as a regular device."* No fake graph, no guesswork.
2. **Native JACK (W12f).** If the user runs slooper under native JACK-on-
   Windows (libjack64.dll discovered, Settings ▸ AUDIO BACKEND), the § 7
   reader works verbatim — the jack crate compiles for Windows with
   zero link-time coupling (`Cargo.toml:81-87`). Law: the reader is gated
   on the ACTIVE BACKEND being JACK, never on the OS; the hot-swap
   (W12g) re-resolves it without a restart.

**Law 10.1 — registry writes live in BOTH backends' entry points** (the
JACK activation path § 5.2; the WASAPI run entry), one module, one format.

**Law 10.2 — liveness probes are cfg-split** (§ 5.3): `/proc` reads on
unix, `OpenProcess`/`GetProcessTimes` on Windows (new `windows` crate
feature: threading — IGRAPH-3 adds it; the gnullvm compile check is the
gate that catches the seam).

**Rejected mechanism (one line each, § 12): named mutex/pipe** — files
follow the in-repo precedent (`mcp-endpoint.json`), carry identity data a
mutex cannot, and need no kernel cleanup on crash.

**IGRAPH-3 status (v318, shipped):** the WASAPI branch is implemented as
designed. `instances::announce(backend, name)` is the ONE registry-write
path — JACK activation passes its assigned client name, the WASAPI run
entry (`wasapi::run`, right after `Evt::Ready` setup) passes `None`. The
Windows liveness probe is real: `OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION)`
+ `GetExitCodeProcess == STILL_ACTIVE` + the `GetProcessTimes` creation time
(FILETIME -> unix ms, `filetime_to_unix_ms`) through the same
`start_matches` PID-reuse verdict as unix; an access-denied open (another
user's process) counts as ALIVE, an unreadable start time never kills an
entry. No new crate feature was needed (`Win32_System_Threading` was
already enabled). The view was already honest from IGRAPH-2
(`graph_mode(os_windows, Wasapi) == NoGraph`: explanation copy + the live
sibling list, no controls, no wires); v318 pins that list against the real
registry. Native JACK-on-Windows keeps the full reader (§ 10.2 branch).
Known limit (stated, not hidden): the registry is per-user
(`%LOCALAPPDATA%\\slooper\\instances`), so a sibling run by ANOTHER Windows
user is not listed under WASAPI.

**10.3 Device list (v438, ROUTE-ALL-W).** The WASAPI view also lists the OS endpoints: `wasapi.rs::publish_graph` feeds the `enumerate()` render/capture endpoints plus WinMM MIDI in/out through `igraph::wasapi_obs` into the ordinary `build_snapshot` (devices = External nodes, ZERO edges) and `igraph::device_groups` renders four fixed groups. Reads happen only while the window is open (`set_graph_watch`), on open/Refresh and on hot-plug change. Wires/patching stay unobservable and unclaimed. Real-hardware verification (a real multi-device box) is parked as a follow-up.

## 11. Implementation split (card decision 6) — the gates this doc sets

| card | id | scope | gate from this doc |
| --- | --- | --- | --- |
| IGRAPH-1 | `t_e8ac217a` | `src/instances.rs` (registry + liveness + marker), `src/igraph.rs` (model + pure builder + reader), manager-loop wiring, `Evt::Graph` | § 5 laws verbatim; § 7 primitives; spike re-verification FIRST on the dev box (remote `get_connections` + marker + pid — the § 2 probes are the exact recipe); e2e pin against live JACK per the `tests/e2e.rs` `e2e_lock()` law |
| IGRAPH-2 | `t_96fc12ea` | button (§ 9.1), subwindow (§ 9.2-9.5), painter, toggles, legend, `vNN_igraph_ui_*` pins | § 9 laws + doctrine; `GraphSnapshot`/`Evt::Graph` shape (§ 6) is FROZEN by this doc so the UI can build against the contract |
| IGRAPH-3 | `t_d73a6666` | registry write in the WASAPI path, degraded view copy, backend-gated reader, cfg seams | § 10 laws; BOTH-OS gates (native + gnullvm clippy/check; windows-native CI suite is the parity arbiter) |

Each card takes the NEXT FREE vNN from the version chain at claim time
(v297 was taken by the bend-wire lane when this doc was written); pins
follow the mandatory acceptance pass (`vNN_` pins green before merge,
same-commit rule for the UI card).

## 12. Rejected alternatives (one line each)

1. **Vendored jack-sys patch adding the `jack_get_clients`/
   `jack_get_all_connection_ids` family** — rejected: pipewire-jack does
   not export those symbols (spike 6), so the reader would dlopen-fail on
   the dominant server; the port-level API covers the need with zero new
   FFI.
2. **pw-dump / PipeWire-native reader as primary** — rejected: PipeWire-
   only feature cliff on JACK2, a process spawn + JSON parse per refresh;
   kept as the § 7 fallback.
3. **Explicit per-instance client names (`slooper-<pid>`)** — rejected:
   changes every user-visible port string (saved selections, pins, docs)
   for zero detection gain; the rename is already handled (v216) and the
   registry records the assigned name.
4. **Name parsing for identity** — rejected: the suffix is server-chosen
   and unpredictable (spike 3: `igtwin-115`); v216 already proves
   name-prefix matching is only good for self-classification, not
   identity.
5. **`request_monitor_by_name` as the "monitor" path** — correction, not
   a choice: it is the CAN_MONITOR audio-loopback API
   (`client_impl.rs:434-438`), not a graph monitor.
6. **`jack_set_port_connect_callback` as the primary refresh** —
   rejected: pipewire-jack delivers third-party link events (spike 5) but
   JACK2 delivery is unverified here and a missed event would leave the
   graph silently stale; kept as the optional § 8.3 latency hook, polling
   stays authoritative.
7. **Named mutex / named pipe for Windows detection** — rejected: files
   follow the in-repo precedent and carry identity data; a mutex releases
   on crash but says nothing about who.
8. **Graph editing (disconnect/reconnect from the window)** — rejected
   for v1: read-only view; patching has established homes; editing would
   widen scope into server-mutation territory.
9. **Full client-graph view (every JACK client as a column)** — rejected:
   the ask is the inter-instance view; externals appear as edge endpoints
   (keeps a 4-instance graph readable).
10. **Modal dialog / inline-in-settings graph** — rejected (§ 9.2): the
    user adjusts devices WHILE watching; the window idiom is the app's
    established companion-surface family.

## 13. Open questions for the operator (flagged, non-blocking)

1. **Reading check (§ 4):** this doc designs Reading A (the read-only
   server patch view). Reading B (per-track cross-instance sends as an
   engine feature) is flagged here per the card's instruction — confirm A,
   or re-scope the series before IGRAPH-1 ships.
2. **MIDI edges default OFF** (§ 6.3) because the auto-connect law makes
   them always-on noise — confirm or flip (one-line change).
3. **Read-only v1** (§ 9.4) — confirm, or schedule the editing card after
   IGRAPH-3.

## 14. Cross-links

- `docs/AGENT-GUIDE.md` docs tree — updated in this commit.
- `docs/MIXER-ROUTING.md` — the intra-instance routing law the § 6.4
  legend's advice ("route the track to master") points at.
- `docs/WINDOWS-PORT.md` W12f/W12g — the native-JACK-on-Windows branch
  of § 10.
- ui-design-doctrine (vault `Projects/slooper/ui-design-doctrine.md`) —
  laws 7/9/10 bind IGRAPH-2 (§ 9.6).