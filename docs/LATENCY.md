# Latency budget & audit (v281, card t_0c0fffb4)

**Measured 2026-12-06 on HunterPC** (pipewire-jack, 48 kHz, debug/citest-profile
numbers unless noted). This file is the audit's permanent record: methodology,
raw numbers, the ranked contributor list, the negotiation-lever proof, and the
honest negative on what was *not* changed and why. The executable rig is
`examples/latency_probe.rs`; the one-command reproduction is
`scripts/latency-audit.sh`.

## TL;DR — the latency budget (default config, this host)

| Term | Value | Share |
|---|---|---|
| **Server period floor** (one observed cycle, active RT client) | **21.33 ms** (1024 frames) | ~99% |
| Same, idle-adapted graph (pipewire power policy) | 42.67 ms (2048 frames) | — |
| Graph traversal (route's own hop count) | 0 extra cycles (6-19 µs jitter) | ~0% |
| Engine contribution (longest live route) | 0.09-0.24 ms (median 0.11-0.18) | <1% |
| Engine contribution, in blocks | **0** (pinned, see below) | 0% |
| Hosted plugin latency | 0 by default; each plugin reports its own (v710: read at open, compensated in offline renders and clip playback; live input is not) | n/a |

**End-to-end, longest realistic live route** (external source → in0 → monitor →
track chain → routing → master chain → out0): **≈ 21.5 ms one-way** at the
default quantum on this host. The engine is already at the structural minimum;
essentially all latency is the server's period structure.

## Methodology

`examples/latency_probe.rs` measures with a **two-client impulse loopback**:

- A **source client** emits a 1-sample impulse (amplitude 1.0) every `gap`
  cycles into its `lsrc` output port; each emit timestamps the **server clock**
  (`client.time()`, µs) into a FIFO.
- A **sink client** detects the impulse's rising edge in its `lsnk` input
  buffer and timestamps arrival on the same clock; it pairs the arrival with
  the oldest pending emit.
- `latency_ms_*` = the emit→arrival delta = **what the route ADDS** on top of
  the server's period structure. `period_floor_ms` = one **observed** process
  cycle = the **structural** one-way floor every client inherits (output is
  queued behind the current period boundary). End-to-end = floor + delta.

**Why two clients are mandatory** (measured, not theoretical): on this host's
pipewire-jack a single-client self-patch **aliases** the in/out port buffers —
the graph passes the buffer pointer straight through, so the probe read its own
write back inside the same callback (delta=0 for 8/8 impulses, zero
information). And a single client that is both source and sink can never
observe same-cycle delivery (its own callback already ran this cycle).

**Why the observed process buffer, not `buffer_size()`**: pipewire-jack's
reported `buffer_size()` is unreliable — it stayed at 1024 while the process
callback actually received 256/512/2048-frame buffers (see the negotiation
proof below). `ps.n_frames()` inside the callback is the only truth; the probe
stores it every cycle and converts with it.

**`--via-slooper` mode** runs the same measurement through slooper's OWN
backend (`slooper::audio::Backend::start()` — the same seam the app and the
e2e suite use): the probe source is patched into slooper's `in0` slot and
slooper's `out0` (mono-downmix routing bits) into the probe sink. The impulse's
journey is the real live-monitoring route.

## Raw numbers

### Server floor & traversal (baseline mode)

```
mode=server-floor  sample_rate=48000
observed_cycle_frames=1024..2048   (fluctuates: pipewire adapts the quantum
                                    as clients join/leave — 2048 when the
                                    graph idles, 1024 with an active RT client)
period_floor_ms=21.3333 (1024) / 42.6667 (2048)
impulses=8/8  delta: min 6-9 µs, median 10-15 µs, max 14-24 µs  → 0 cycles
```

Same-cycle topological delivery confirmed: the graph itself adds **zero**
cycles to any route; only jitter (µs-scale scheduling) remains.

### Full live route (`--via-slooper`, default quantum)

```
route=in0->monitor->master->out0   (slooper's real backend, monitor path)
impulses=6..8/8  observed_cycle_frames=1024
engine delta: min 90-92 µs, median 108-181 µs, max 115-239 µs (run-to-run)
→ 0 cycles; the route adds ~0.1-0.2 ms of processing on top of the floor
```

The impulse passes the complete monitor route end-to-end at unity amplitude —
the route works, and the engine's latency contribution is sub-millisecond
processing time, **zero blocks**.

### Engine cost decomposition (`v281_rt_block_cost_budget`, dev profile)

Worst-case rig: 16 tracks (app default) × 3 script FX + acyclic routing
fan-out (every track → next two + master) + 2-slot master chain. Cumulative
configs decompose the cost (µs/block):

| config | n=1024 | n=512 | n=256 | n=64 |
|---|---|---|---|---|
| bare-16t | 457 | 242 | 138 | 60 |
| +3fx-per-track | 1539 | 785 | 411 | 130 |
| +route-fanout | 2218 | 1126 | 583 | 173 |
| +master-fx (WORST) | 2223 | 1141 | 586 | 174 |

Worst case as a share of the period: **10.4%** @1024 (21.33 ms), **10.7%**
@512 (10.67 ms), **11.0%** @256 (5.33 ms), **13.0%** @64 (1.33 ms). CPU
headroom is healthy at every quantum — per-block cost is **not** a latency
contributor unless it approaches the period (xrun territory), which it does
not. The routing fan-out (MIX-RT-1) is the largest single component (~680 µs
@1024, ~30% of worst case) but only **3.2% of the default period** — a CPU
cost, not a latency cost. Release/citest builds run these numbers lower still.

### Negotiation-lever proof (`--set-buf N`)

`set_buffer_size()` is **accepted** by pipewire-jack and the observed process
buffer follows the request — but the consequences are not what the "smaller
quantum = lower latency" intuition predicts:

| requested | observed cycle | traversal delta | verdict |
|---|---|---|---|
| (default) | 1024-2048 | ~0.01 ms | floor 21.3-42.7 ms |
| **512** | 512 | **0.010 ms (clean)** | **floor 10.67 ms — safe halving** |
| **256** | 256 | **64.0-64.2 ms (12 cycles!)** | **TRAP — worse than any default** |
| 2048 | 2048 | 0.013 ms (clean) | floor 42.67 ms |

- The 256-quantum penalty **reproduced exactly** across runs (64.005 /
  64.139 ms): forcing a quantum below ~512 makes the server graph reconfigure
  with a large hidden delay stage. It is **invisible to the requesting client**
  (n_frames correctly reports 256) — only a traversal measurement like this
  probe's sees it.
- `buffer_size()` reporting lied in both directions (reported 1024/2048 while
  the process buffer was 256/512) — any negotiation code that trusts the
  report is misled; observe `n_frames`.
- The probe **restores and verifies**: after the proof it re-requests the
  startup quantum and confirms via a throwaway observer client that the
  observed cycle matches (one retry, then an honest warning). The audit never
  leaves the system's audio graph changed.

## Ranked contributors (with evidence)

1. **Server period quantum — 21.33 ms (99%+ of the route).** The structural
   floor; everything else is noise on top. Moves only via server-side
   configuration or the negotiation lever (below).
2. **Idle quantum adaptation — up to 42.67 ms.** pipewire runs the graph at
   2048 when idle and drops to 1024 with an active RT client. A user measuring
   "latency" on an idle graph sees double the floor.
3. **Engine processing — 0.09-0.24 ms (<1%).** Zero blocks (pinned) plus
   sub-millisecond block processing on the longest route.
4. **Graph traversal — 0 cycles.** Same-cycle topological delivery; nothing
   to cut.
5. **Hosted plugin latency — 0 by default, REPORTED since v710.** Each
   VST2/VST3/CLAP plugin reports its own latency (`initialDelay` /
   `getLatencySamples` / `clap.latency`); slooper reads it once at open
   (`StageEntry::latency_samples`, shown per slot as `latency_samples` in
   MCP `chain.list`). **Offline renders (export, stems, selection, clip and
   preview bounces, VSTi bounces) COMPENSATE it** — the pass feeds the
   plugin `L` extra zeros and discards its first `L` output samples, so the
   rendered audio is sample-aligned with the dry path. The **live path does
   not compensate the live monitor**: monitoring through a lookahead plugin
   still sounds `L` samples late (a live input cannot be read ahead).
   **Live clip playback IS compensated since v790**: a track whose chain
   reports latency `L` reads its clip windows `L` samples AHEAD
   (`Proc::pdc_leads` + `clip_read_segments`), so the plugin's delayed
   output lands on the grid next to dry tracks; fades / crossfades follow
   the source timeline and a looping transport wraps the look-ahead to the
   loop start. Limits: the first `L` samples after a cold start or seek on a
   latent track stay silent (the plugin is not primed), tracks whose
   pre-chain sum feeds a routing destination or a sidechain keep the
   report-only behaviour, VSTi/MIDI tracks and the live keyboard are not
   compensated, and the alignment is exact when the engine block is a
   multiple of the plugin block (512; the 1024 default). Recording is
   unaffected (takes capture the dry input).
6. **Per-block CPU — 10-13% of period worst case.** Not a latency contributor
   at any tested quantum; the budget walls in the cost pin catch structural
   regressions (≥2× cost growth).

## The cut decision (honest negative)

The card asked to cut the top contributors "without changing audio quality nor
program functionality". The measurement says the only contributor worth cutting
is the **server period quantum** — and cutting it from inside the app is
**rejected**, with numbers:

- **It is a system-wide knob.** The JACK quantum is global: a silent request
  from slooper would change the latency/CPU profile of *every* JACK client on
  the system. That is a behavior change that must never be silent.
- **The penalty is invisible to the requester.** The 256-quantum trap (+64 ms)
  proves a client cannot self-verify that its requested quantum is safe — only
  a traversal measurement (this probe) sees it. An app that requests 256 "for
  lower latency" could ship a 3× regression it cannot detect.
- **Behavior varies per server.** Real jackd treats client buffer-size requests
  as no-ops (the server admin owns the period); pipewire-jack honors them
  globally. The same code path means different things on different servers.

**What was done instead** (the safe cuts that *are* available):

- The engine side is already at the structural minimum and is now **pinned**:
  `v281_monitor_route_same_block` and `v281_playback_start_first_audio` redden
  if any future staging/priming/queueing adds a block between input and output;
  `v281_rt_block_cost_budget` reddens if per-block cost grows ≥2×.
- The lever is **documented with numbers** so the user/system owner can pull it
  safely: set pipewire's quantum (or `jackd -p`) to **512** for a clean halving
  to ~10.7 ms; **never 256** on this server class. Verify any change with
  `scripts/latency-audit.sh` (it measures, it does not assume).
- No quality/precision trade was made anywhere: the audit is measurement-only;
  every code change is additive (a new example, new pins, docs). The bit-exact
  MIX-RT-1 routing family is untouched and green.

## Findings for future workers

- **REWIRE gap (robustness, not latency):** after an *external* quantum change
  the server graph recreates and drops cross-client connections; slooper's
  backend did **not** re-apply its port layout within 8 s (the probe reported
  `REWIRE_FAILED` and the route stayed dead until a manual re-apply). A future
  card should make the manager react to buffer-size/connection-loss events
  (see `src/audio/rt_recovery.rs`). The probe re-issues `Cmd::Apply` itself as
  a workaround and reports honestly when that fails.
- **The buffer-size callback stub** (`src/audio/jack.rs`, the `None` teardown
  null) is harmless: the engine is block-size agnostic (`process_block` takes
  `n`), and nothing in the latency path depends on the callback. Inventory
  confirmed, no change made.
- **Quantum fluctuation is real:** the same idle graph measured 2048 in one run
  and 1024 in another (pipewire adapts as clients join/leave). Any latency
  claim must state the observed cycle, never assume one.
- **Measurement traps encoded in the probe** (don't rediscover them): buffer
  aliasing on self-patch; `buffer_size()` lying; emit-FIFO staleness across a
  wiring gap (the probe clears it post-Apply); pipewire-jack refusing
  connections from not-yet-active clients (connect after activation, with
  retry); `activate_async` consuming the client (deactivate/reactivate dance
  for the negotiation proof).

## Reproduction

```sh
scripts/latency-audit.sh          # all modes + negotiation proof, one command
# or individually:
cargo build --example latency_probe
./target/debug/examples/latency_probe                        # server floor
./target/debug/examples/latency_probe --via-slooper          # full live route
./target/debug/examples/latency_probe --set-buf 512          # lever proof (512)
./target/debug/examples/latency_probe --set-buf 256          # lever proof (trap)
cargo test --lib v281_                                        # engine pins (quick)
cargo test --lib v281_rt_block_cost_budget -- --ignored       # cost table (slow)
```

Requires a running JACK/PipeWire-JACK server (the probe never starts one —
`NO_START`, same ethos as the app). `LATENCY_DEBUG=1` traces cycles in the
handler. Output is `KEY=*** lines plus a human summary.