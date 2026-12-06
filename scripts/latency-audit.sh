#!/usr/bin/env bash
# v281 latency audit — reproducible measurement wrapper (card t_0c0fffb4).
#
# Runs examples/latency_probe.rs in every mode and prints the KEY=***
# records: server floor, the full live route through slooper's real
# backend, and the buffer-size negotiation proof (512 = clean halving,
# 256 = the measured trap). The probe RESTORES the startup quantum and
# verifies the restore by observation — it never leaves the system's
# audio graph changed.
#
# Requires a running JACK/PipeWire-JACK server (the probe never starts
# one — NO_START, same ethos as the app). Findings & budget: docs/LATENCY.md.
set -euo pipefail
cd "$(dirname "$0")/.."

BIN=target/debug/examples/latency_probe
echo "== building probe =="
cargo build --example latency_probe

KEEP='impulses|observed_cycle_frames|period_floor_ms|latency_us|latency_ms|delta_cycles|peak_amplitude|summary|requested|actual_buffer_size|restored|REWIRE|result='

echo
echo "== 1. server floor (two-client loopback, baseline) =="
timeout 90 "$BIN" --impulses 8 | grep -E "$KEEP" || true

echo
echo "== 2. full live route (via slooper's real backend) =="
timeout 120 "$BIN" --via-slooper --impulses 8 | grep -E "$KEEP" || true

echo
echo "== 3. negotiation proof: request 512 (clean halving) =="
timeout 120 "$BIN" --impulses 6 --set-buf 512 | grep -E "$KEEP" || true

echo
echo "== 4. negotiation proof: request 256 (the measured trap) =="
timeout 120 "$BIN" --impulses 6 --set-buf 256 | grep -E "$KEEP" || true

echo
echo "== 5. engine cost table (slow-tier pin) =="
cargo test --lib v281_rt_block_cost_budget -- --ignored --nocapture 2>&1 \
  | grep -E "bare-16t|fx-per-track|route-fanout|master-fx|test result" || true

echo
echo "== done (quantum restored + verified by the probe) =="