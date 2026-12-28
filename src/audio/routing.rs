// v186 (MIX-RT-1, card t_06f3524b): the track-routing graph core.
//
// Design authority: docs/MIXER-ROUTING.md (binding). Every track's
// contribution — v253 (§ 4 amendment): the mono pre-chain, post-trim
// signal `acc[t] × av`, PLUS everything the node itself received — fans
// out to a DESTINATION SET: MASTER and/or any subset of the other tracks
// (the FL track-as-bus model — a bus is just a track). A track destination
// receives the material at its CHAIN INPUT (§ 4.1): the destination's FX
// chain processes it. u8 wire encoding: 0..=127 = track, 255 = MASTER,
// 128..=254 reserved (future hardware slots). v254 (§ 7 amendment): the
// set may ALSO be EMPTY — a nowhere track feeds no master and no track
// (inaudible), contributes no edges to the graph, and is still a live
// sidechain participant (§ 9 disjointness, docs/SIDECHAIN.md).
//
// This module is the PURE core — the same code decides the graph for the RT
// mix (materialized on a generation bump, zero allocations in steady state),
// the project loader (normalization + deterministic cycle breaker), and the
// `render_tracks` export mirror (the export-speakers-agreement law). No
// threads, no atomics, no clocks: unit-testable by construction.
//
// Cycle policy (§ 6): the graph is a DAG, enforced everywhere; the RT thread
// NEVER checks. The setter clears the self bit, the loader runs `normalize_routes`
// (deterministic breaker, ascending (src, dst) order), and `RouteGraph::build`
// debug_asserts every node is emitted — a cycle reaching RT is a bug.

use super::MAX_LOOPS;

/// u8 wire value for the master-out destination (§ 3).
pub const MASTER_DEST: u8 = 255;

/// v186 structural bound on routing edges one block can carry — every track
/// may route to every other track (MAX_LOOPS senders x MAX_LOOPS destinations).
/// NOT a truncation cap: the RT edge table is grown ONCE to EXACTLY this, so
/// an append can never be refused (the v117 `MAX_SC_EDGES` law; a 128-track
/// full fan-out always fits — t_7609b30f "no silent caps").
pub const MAX_ROUTE_EDGES: usize = MAX_LOOPS * MAX_LOOPS;

/// A materialized routing graph: topological node order + flat per-node
/// destination lists. All RT-reachable state lives in fixed-size arrays or
/// reused buffers — building one allocates nothing after the first growth.
#[derive(Clone)]
pub struct RouteGraph {
    /// Involved nodes (senders with a non-empty destination mask ∪ tracks with
    /// an incoming edge), topologically ordered (a node precedes its
    /// destinations), ties broken by ascending index — deterministic (§ 6.4).
    pub topo: [u8; MAX_LOOPS],
    pub n_topo: usize,
    /// Nodes with >=1 incoming edge: their receive accumulators must be
    /// zeroed at block start (the only buffers the summing stage touches).
    pub needs_acc: [u8; MAX_LOOPS],
    pub n_needs_acc: usize,
    /// Destination slices: node `t`'s destinations are `dsts[off[t]..off[t+1]]`
    /// (the caller owns the `dsts` buffer; build fills it below MAX_ROUTE_EDGES).
    pub off: [u32; MAX_LOOPS + 1],
    /// Nodes carrying >=1 incoming edge (fast membership test for the summing
    /// stage; mirrors `needs_acc` as a bit-indexed bool array).
    pub has_in: [bool; MAX_LOOPS],
    /// v253: nodes carrying >=1 OUTGOING track edge, in topological order
    /// (a source precedes its destinations). The RT in-loop edge sum walks
    /// exactly this list per sample so cascades accumulate before the
    /// downstream sender is evaluated (§ 4.1/§ 4.3).
    pub senders: [u8; MAX_LOOPS],
    pub n_senders: usize,
    /// True when EVERY track routes to {MASTER} only — the project takes
    /// today's untouched code path, bit-for-bit (§ 4.5 bit-exactness law).
    pub fast: bool,
}

impl Default for RouteGraph {
    fn default() -> Self {
        Self {
            topo: [0; MAX_LOOPS],
            n_topo: 0,
            needs_acc: [0; MAX_LOOPS],
            n_needs_acc: 0,
            off: [0; MAX_LOOPS + 1],
            has_in: [false; MAX_LOOPS],
            senders: [0; MAX_LOOPS],
            n_senders: 0,
            fast: true,
        }
    }
}

impl RouteGraph {
    /// Materialize the live routing tables from the engine's mask/master
    /// snapshot. `dsts` receives the flat destination lists and grows ONCE to
    /// the structural bound `MAX_ROUTE_EDGES` at the first edge (v117
    /// grow-once law — steady state allocates nothing).
    ///
    /// The release path NEVER rejects a cyclic input (the RT never checks):
    /// Kahn emits what it can, and any cycle-leftover nodes are appended in
    /// ascending order so the pass stays total and deterministic. A leftover
    /// is a `debug_assert` — reaching it means the setter/loader law broke.
    pub fn build(
        mask: &[u128; MAX_LOOPS],
        master: &[bool; MAX_LOOPS],
        dsts: &mut Vec<u8>,
    ) -> RouteGraph {
        let mut g = RouteGraph::default();
        let mut indeg = [0u16; MAX_LOOPS];
        let mut involved = [false; MAX_LOOPS];
        let mut n_involved = 0usize;
        let mut fast = true;
        let mut total_edges = 0usize;
        // Pass 1: involved set, offsets, in-degree, fast-path verdict.
        for t in 0..MAX_LOOPS {
            let m = mask[t];
            if m == 0 && master[t] {
                // default route — contributes nothing to the graph (§ 7).
                continue;
            }
            fast = false;
            if m != 0 && !involved[t] {
                involved[t] = true;
                n_involved += 1;
            }
            let mut cnt = 0u32;
            let mut mm = m;
            while mm != 0 {
                let d = mm.trailing_zeros() as usize;
                mm &= mm - 1;
                if !involved[d] {
                    involved[d] = true;
                    n_involved += 1;
                }
                indeg[d] += 1;
                cnt += 1;
            }
            total_edges += cnt as usize;
            g.off[t + 1] = cnt;
        }
        if dsts.len() < MAX_ROUTE_EDGES && total_edges > 0 {
            // Grow-once: the first non-default edge ever pays the whole
            // structural bound; every later build finds it at length.
            dsts.resize(MAX_ROUTE_EDGES, 0);
        }
        // Prefix-sum offsets so node `t`'s slice is off[t]..off[t+1].
        let mut sum = 0u32;
        for t in 0..MAX_LOOPS {
            sum += g.off[t + 1];
            g.off[t + 1] = sum;
        }
        // Fill the flat destination lists (ascending dest order per sender).
        for (t, m0) in mask.iter().enumerate() {
            let mut k = g.off[t] as usize;
            let mut mm = *m0;
            while mm != 0 {
                let d = mm.trailing_zeros() as usize;
                mm &= mm - 1;
                dsts[k] = d as u8;
                k += 1;
            }
        }
        for (t, &v) in indeg.iter().enumerate() {
            if v > 0 {
                g.needs_acc[g.n_needs_acc] = t as u8;
                g.n_needs_acc += 1;
                g.has_in[t] = true;
            }
        }
        // Pass 2: Kahn topological order over the involved nodes, ascending
        // index ties (deterministic law: rebuilds of equal inputs are equal).
        let mut left = indeg;
        loop {
            let mut pick = usize::MAX;
            for t in 0..MAX_LOOPS {
                if involved[t] && left[t] == 0 {
                    pick = t;
                    break;
                }
            }
            if pick == usize::MAX {
                break;
            }
            involved[pick] = false;
            g.topo[g.n_topo] = pick as u8;
            g.n_topo += 1;
            let mut mm = mask[pick];
            while mm != 0 {
                let d = mm.trailing_zeros() as usize;
                mm &= mm - 1;
                left[d] = left[d].saturating_sub(1);
            }
        }
        if g.n_topo < n_involved {
            // Cycle residue: unreachable while EVERY writer refuses cycles —
            // loader breaker, MCP `route_set`, popup/chooser `route_track_row`
            // and the Shift-run (`route_apply_toggle`, pin
            // v446_route_shift_run_skips_cycle_closing_dest).
            debug_assert!(false, "routing cycle reached RT materialization");
            // Deterministic best-effort append so no node silently vanishes
            // from the pass (release builds keep sounding whatever the order
            // admits; ascending order = reproducible).
            for (t, &inv) in involved.iter().enumerate() {
                if inv {
                    g.topo[g.n_topo] = t as u8;
                    g.n_topo += 1;
                }
            }
        }
        // v253: sender walk order — nodes with outgoing track edges, in the
        // topological order just emitted (a source always precedes its
        // destinations, so the RT in-loop sum accumulates cascades first).
        for k in 0..g.n_topo {
            let t = g.topo[k] as usize;
            if mask[t] != 0 {
                g.senders[g.n_senders] = t as u8;
                g.n_senders += 1;
            }
        }
        g.fast = fast;
        g
    }
}

/// u8 wire row -> runtime (track-destination mask, master_on). Reserved
/// values 128..=254 are dropped (defensive; the loader normalization runs
/// first). `master_on` = the row carries 255.
pub fn row_to_mask(row: &[u8]) -> (u128, bool) {
    let mut m = 0u128;
    let mut master = false;
    for &d in row {
        if d == MASTER_DEST {
            master = true;
        } else if d < MAX_LOOPS as u8 {
            m |= 1u128 << d;
        }
    }
    (m, master)
}

/// Runtime (mask, master_on) -> canonical u8 wire row: track destinations in
/// ascending order, MASTER value last when set. A fully empty runtime pair
/// writes the empty row `[]` — nowhere, a legal persisted state (v254 § 7;
/// pre-v254 this normalized to the never-empty default `{MASTER}`).
pub fn mask_to_row(mask: u128, master: bool) -> Vec<u8> {
    let mut row = Vec::with_capacity(9);
    let mut mm = mask;
    while mm != 0 {
        let d = mm.trailing_zeros() as u8;
        mm &= mm - 1;
        row.push(d);
    }
    if master {
        row.push(MASTER_DEST);
    }
    row
}

/// Loader normalization + deterministic cycle breaker (doc § 8, order fixed):
/// per row drop out-of-range destinations (>= `n_tracks` but != 255), drop
/// self-destinations, dedup — a row left EMPTY stays empty = nowhere (v254
/// § 7; pre-v254 an empty row normalized to `{MASTER}`). Then run the § 6.3
/// breaker over all rows — it MAY also empty a row, same nowhere outcome.
/// Returns the normalized rows (index = track) and the number of
/// CYCLE-dropped edges (the loader echoes them ONCE: `dropped N routing
/// edge(s) — cycle`). Reserved 128..=254 entries are dropped too. NOTE the
/// loader's separate law (ui.rs apply_load): rows ABSENT from the file
/// default to `[255]` before they ever reach here — row presence is the
/// legacy switch (§ 7).
pub fn normalize_routes(rows: &[Vec<u8>], n_tracks: usize) -> (Vec<Vec<u8>>, usize) {
    let n = n_tracks.clamp(1, MAX_LOOPS);
    // Track slots are bounded by MAX_LOOPS; rows past the table (a
    // hand-edited file) are dropped — there is no track to route from.
    let rows = &rows[..rows.len().min(MAX_LOOPS)];
    // Stage 1: per-row entry normalization.
    let mut out: Vec<Vec<u8>> = Vec::with_capacity(rows.len());
    for (t, row) in rows.iter().enumerate() {
        let mut m = 0u128;
        let mut master = false;
        for &d in row {
            if d == MASTER_DEST {
                master = true;
            } else if (d as usize) < n && d as usize != t {
                m |= 1u128 << d;
            }
        }
        out.push(mask_to_row(m, master));
    }
    // Stage 2: cycle breaker (§ 6.3). Consider track->track edges in ASCENDING
    // (source, destination) order; insert edge-by-edge; drop an edge whose
    // SOURCE is reachable from its DESTINATION through already-accepted edges
    // (that would close a loop). Master edges can never sit on a loop (master
    // is a pure sink) and are not part of the breaker.
    let mut accepted = [0u128; MAX_LOOPS];
    let mut dropped = 0usize;
    for (t, row) in out.iter_mut().enumerate() {
        let mut keep: Vec<u8> = Vec::with_capacity(row.len());
        let mut track_dsts: Vec<u8> = row
            .iter()
            .copied()
            .filter(|d| *d != MASTER_DEST)
            .collect();
        track_dsts.sort_unstable();
        for d in track_dsts {
            let d = d as usize;
            if reachable(&accepted, d, t) {
                dropped += 1; // accepting t->d would close a cycle
                continue;
            }
            accepted[t] |= 1u128 << d;
            keep.push(d as u8);
        }
        if row.contains(&MASTER_DEST) {
            keep.push(MASTER_DEST);
        }
        // v254 § 7: the breaker MAY leave a set empty — nowhere is legal.
        // (Pre-v254 this spot re-added MASTER: "the breaker cannot empty
        // a set".)
        *row = keep;
    }
    (out, dropped)
}

/// Is `target` reachable from `from` through `edges` (adjacency masks)?
fn reachable(edges: &[u128; MAX_LOOPS], from: usize, target: usize) -> bool {
    let mut seen = 1u128 << from;
    let mut stack = [from as u8; MAX_LOOPS];
    let mut sp = 0usize;
    stack[sp] = from as u8;
    sp += 1;
    while sp > 0 {
        sp -= 1;
        let mut m = edges[stack[sp] as usize];
        if m & (1u128 << target) != 0 {
            return true;
        }
        while m != 0 {
            let d = m.trailing_zeros() as usize;
            m &= m - 1;
            let b = 1u128 << d;
            if seen & b == 0 {
                seen |= b;
                stack[sp] = d as u8;
                sp += 1;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn masks_from(edges: &[(usize, usize)]) -> [u128; MAX_LOOPS] {
        let mut m = [0u128; MAX_LOOPS];
        for &(s, d) in edges {
            m[s] |= 1u128 << d;
        }
        m
    }

    #[test]
    fn v186_rt_graph_build_no_truncation_127() {
        // R10/R2: a 128-track project with track 0 fanning out to ALL 127
        // other tracks must materialize EVERY edge (no silent cap — the
        // t_7609b30f law). Also assert the structural bound itself.
        assert_eq!(MAX_ROUTE_EDGES, 16384);
        assert_eq!(MAX_ROUTE_EDGES, MAX_LOOPS * MAX_LOOPS, "the full matrix");
        assert_eq!(MASTER_DEST, 255);
        let mut masks = [0u128; MAX_LOOPS];
        for d in 1..MAX_LOOPS {
            masks[0] |= 1u128 << d;
        }
        let master = [true; MAX_LOOPS];
        let mut dsts = Vec::new();
        let g = RouteGraph::build(&masks, &master, &mut dsts);
        assert!(!g.fast);
        assert_eq!(g.off[1], 127, "all 127 fan-out edges materialize");
        assert_eq!(dsts.len(), MAX_ROUTE_EDGES, "grow-once to the bound");
        assert_eq!(g.n_topo, 128);
        assert_eq!(g.topo[0], 0, "the sender is emitted first");
        assert_eq!(g.n_needs_acc, 127);
    }

    #[test]
    fn v186_rt_graph_topo_deterministic() {
        // R2: equal inputs produce byte-equal graphs (the loader/RT/export
        // parity law), and chains order topologically: A->B->C.
        let m = masks_from(&[(0, 1), (1, 2)]);
        let master = [true; MAX_LOOPS];
        let mut d1 = Vec::new();
        let mut d2 = Vec::new();
        let g1 = RouteGraph::build(&m, &master, &mut d1);
        let g2 = RouteGraph::build(&m, &master, &mut d2);
        assert_eq!(g1.off[..], g2.off[..]);
        assert_eq!(g1.topo[..g1.n_topo], g2.topo[..g2.n_topo]);
        let pos = |t: u8| g1.topo[..g1.n_topo].iter().position(|x| *x == t).unwrap();
        assert!(pos(0) < pos(1) && pos(1) < pos(2), "topo order follows edges");
    }

    #[test]
    fn v186_rt_graph_fast_verdict() {
        // R3: an untouched project reports fast; ANY non-default route —
        // including a bus-only set (master off) — flips it.
        let masks = [0u128; MAX_LOOPS];
        let mut dsts = Vec::new();
        let g = RouteGraph::build(&masks, &[true; MAX_LOOPS], &mut dsts);
        assert!(g.fast && g.n_topo == 0 && dsts.is_empty());
        let mut master = [true; MAX_LOOPS];
        master[7] = false;
        let g = RouteGraph::build(&masks, &master, &mut dsts);
        assert!(!g.fast, "master-off alone is a non-default route");
    }

    #[test]
    fn v186_rt_cycle_breaker_deterministic() {
        // R5: A(0)->B(1) accepted, then B->A closes a loop: the edge whose
        // SOURCE (1) is reachable from its DESTINATION (0) drops — exactly
        // the SECOND edge in ascending (src,dst) order.
        let rows = vec![vec![1u8], vec![0u8]];
        let (out, dropped) = normalize_routes(&rows, 2);
        assert_eq!(dropped, 1);
        // § 7: a bus-only set STAYS bus-only — the breaker never
        // force-adds MASTER; and (v254 § 7 amendment) a row the breaker
        // LEFTS EMPTY stays empty = nowhere (pre-v254 it got {MASTER}).
        assert_eq!(out[0], vec![1u8], "first edge kept (bus-only stays bus-only)");
        assert_eq!(out[1], Vec::<u8>::new(), "closing edge dropped -> nowhere (v254 § 7)");

        // Longer loop 0->1->2->0: only the closing edge (2,0) drops.
        let rows = vec![vec![1u8], vec![2u8], vec![0u8]];
        let (out, dropped) = normalize_routes(&rows, 3);
        assert_eq!(dropped, 1);
        assert_eq!(out[2], Vec::<u8>::new(), "breaker-emptied row = nowhere (v254 § 7)");
        assert_eq!(out[0], vec![1u8]);
        assert_eq!(out[1], vec![2u8]);
    }

    #[test]
    fn v186_rt_loader_normalizes_order() {
        // R4/R5 § 8 order: out-of-range dropped, self dropped, dedup;
        // reserved 128..=254 dropped; a kept bus-only row stays
        // bus-only. RETARGETED v254 (§ 7 amendment): a row that entry-
        // pruning LEAVES empty stays empty = nowhere — the empty ⇒
        // {MASTER} fallback is gone (rows ABSENT from a file still
        // default to {MASTER}; that law lives in apply_load + its
        // v197/v254 UI pins).
        let rows = vec![
            vec![3u8, 3, MASTER_DEST],           // dedup keeps one 3
            vec![1u8],                            // self-dest dropped -> nowhere
            vec![40u8],                           // >= n_tracks(2) -> nowhere
            vec![],                               // explicit empty -> nowhere
            vec![0u8, 200u8, MASTER_DEST],        // reserved 200 dropped, 0 + MASTER kept
        ];
        let (out, dropped) = normalize_routes(&rows, 2);
        assert_eq!(dropped, 0);
        assert_eq!(out[0], vec![MASTER_DEST]); // 3 is OOR for n_tracks=2 too
        assert_eq!(out[1], Vec::<u8>::new(), "emptied by pruning = nowhere (v254 § 7)");
        assert_eq!(out[2], Vec::<u8>::new(), "emptied by pruning = nowhere (v254 § 7)");
        assert_eq!(out[3], Vec::<u8>::new(), "explicit [] row = nowhere (v254 § 7)");
        assert_eq!(out[4], vec![0, MASTER_DEST]);
    }

    #[test]
    fn v186_rt_legacy_migration_master_only() {
        // R6 migration, RETARGETED v254 (§ 7/§ 8): rows ABSENT from the
        // file are the legacy case and the loader (apply_load) defaults
        // EACH to [255] BEFORE normalizing — normalize_routes itself
        // must not invent MASTER: a PRESENT row that is empty stays
        // empty (nowhere). The all-{MASTER} legacy outcome is pinned
        // end-to-end in the UI (v197_route_persist_reload, v254 pins).
        let (out, dropped) = normalize_routes(&[], 16);
        assert!(out.is_empty() && dropped == 0);
        let (out, _) = normalize_routes(&[vec![], vec![]], 2);
        assert_eq!(out[0], Vec::<u8>::new(), "present [] row stays nowhere");
        assert_eq!(out[1], Vec::<u8>::new(), "present [] row stays nowhere");
        // ...while a [255] row (what the loader now writes for absent
        // rows) round-trips as {MASTER}:
        let (out, _) = normalize_routes(&[vec![MASTER_DEST]], 2);
        assert_eq!(out[0], vec![MASTER_DEST]);
    }

    #[test]
    fn v186_rt_breaker_keeps_bus_only_set() {
        // § 7: routing a track to buses only is a SUPPORTED persisted state;
        // the breaker/never-empty must not force master back on.
        let rows = vec![vec![1u8], vec![MASTER_DEST]];
        let (out, dropped) = normalize_routes(&rows, 2);
        assert_eq!(dropped, 0);
        assert_eq!(out[0], vec![1], "bus-only row stays bus-only");
    }

    #[test]
    fn v186_rt_row_mask_roundtrip() {
        // R1 encoding law both ways. v254 (§ 7): the empty pair
        // (mask 0, master off) round-trips as the EMPTY row — nowhere
        // (pre-v254 this was the never-empty `vec![MASTER_DEST]`).
        let (m, master) = row_to_mask(&[3, 7, MASTER_DEST]);
        assert_eq!(m, (1 << 3) | (1 << 7));
        assert!(master);
        assert_eq!(mask_to_row(m, master), vec![3u8, 7, MASTER_DEST]);
        assert_eq!(mask_to_row(0, false), Vec::<u8>::new(), "nowhere row (v254 § 7)");
        let (m, master) = row_to_mask(&[]);
        assert_eq!(m, 0);
        assert!(!master, "empty row reads as nowhere, not master-only");
        let (m, master) = row_to_mask(&[200u8, 5]);
        assert_eq!(m, 1 << 5);
        assert!(!master);
    }

    #[test]
    fn v254_nowhere_graph_contributes_no_edges() {
        // § 7 amendment + § 6: a nowhere track (mask 0, master OFF)
        // flips the all-master fast verdict (the silent-mute path must
        // never be swallowed by the bit-exact fast path) yet contributes
        // ZERO edges, ZERO receive targets and ZERO senders.
        let masks = [0u128; MAX_LOOPS];
        let mut master = [true; MAX_LOOPS];
        let mut dsts = Vec::new();
        // Untouched project: the fast verdict, and nothing in the graph.
        let g = RouteGraph::build(&masks, &master, &mut dsts);
        assert!(g.fast && g.n_topo == 0 && dsts.is_empty());
        master[5] = false;
        let g = RouteGraph::build(&masks, &master, &mut dsts);
        assert!(!g.fast, "a nowhere set flips the fast verdict");
        assert_eq!(g.n_topo, 0, "nowhere is not graph-involved");
        assert_eq!(g.n_needs_acc, 0);
        assert_eq!(g.n_senders, 0);
        assert!(dsts.is_empty());
        assert!(g.off.iter().all(|&o| o == 0));
    }

    #[test]
    fn v254_nowhere_dead_end_bus_sums_but_forwards_nothing() {
        // A bus that RECEIVES but routes nowhere (0->1, master[1] off):
        // node 1 is involved (incoming edge -> needs_acc/has_in, its
        // chain runs over the sum, § 4.3/§ 7) but carries no outgoing
        // edge — off/1/senders show the zero out-degree, and the sender
        // walk still starts at the source (topo order preserved).
        let m = masks_from(&[(0, 1)]);
        let mut master = [true; MAX_LOOPS];
        master[1] = false;
        let mut dsts = Vec::new();
        let g = RouteGraph::build(&m, &master, &mut dsts);
        assert!(!g.fast);
        assert_eq!(g.n_topo, 2);
        assert_eq!(g.topo[0], 0, "the sender precedes its destination");
        assert!(g.has_in[1] && !g.has_in[0]);
        assert_eq!(g.n_needs_acc, 1);
        assert_eq!(g.needs_acc[0], 1);
        assert_eq!(g.off[1] - g.off[0], 1, "node 0 has its one edge");
        assert_eq!(g.off[2] - g.off[1], 0, "the nowhere bus has ZERO out-edges");
        assert_eq!(g.n_senders, 1, "node 1 forwards nothing");
        assert_eq!(g.senders[0], 0);
    }
}
