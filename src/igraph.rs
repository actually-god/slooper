//! v298 (IGRAPH-1): the inter-instance routing graph — data model +
//! PURE snapshot builder (docs/INTER-INSTANCE.md § 6).
//!
//! The model below is FROZEN by the design doc: IGRAPH-2 (the UI window,
//! card t_96fc12ea) builds against it, so field shapes change only with a
//! doc revision. The jack-API enumeration that FILLS [`ObsGraph`] lives in
//! `src/audio/jack.rs` next to `send_ports` (W5: all jack-crate vocabulary
//! stays there; this module is pure data + pure functions — unit-testable
//! without a server, which is exactly what the acceptance pins need).
//!
//! Laws implemented here (docs/INTER-INSTANCE.md):
//! - 5.6 classification: `Self` / `Sibling` (registry- or marker-verified,
//!   decided by the reader and passed in as [`ObsClient`]) / `External`
//!   (only ever an edge endpoint — never silently promoted from a
//!   name-lookalike);
//! - 6.1 edge derivation: output-side → input-side from port flags,
//!   deduped per (client, port) pair — a link seen from BOTH endpoints
//!   yields ONE edge;
//! - 6.2 visibility: ports/edges of hidden (disabled-device) clients never
//!   appear — the graph can never show a wire the settings UI refuses to
//!   list;
//! - 6.3 MIDI edges: an edge touching a `midi_in` port (or a midi-typed
//!   endpoint) is [`EdgeKind::Midi`];
//! - 5.5 staleness: the snapshot is rebuilt WHOLE from what the reader
//!   observed — a vanished sibling simply disappears; no tombstones.

use std::collections::{HashMap, HashSet};

/// The client-uuid property key every slooper instance stamps on
/// activation (Law 5.4, design spike 4). Server-side per client uuid: it
/// dies with the client, so there is no stale-marker problem.
pub const MARKER_KEY: &str = "https://slooper.app/ns#instance";

/// The MIDI slot port's short name (Law 6.3's name clause).
pub const MIDI_PORT_SHORT: &str = "midi_in";

// ── frozen model (§ 6) ────────────────────────────────────────────────────

/// What a node IS in the graph (Law 5.6). `Self_` spelled with the
/// trailing underscore exactly as the design doc writes it (`Self` is a
/// keyword).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeKind {
    Self_,
    Sibling,
    External,
}

/// One client column of the graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphNode {
    /// Assigned JACK client name ("slooper-115" — never parsed for
    /// identity, Law 5.1).
    pub client: String,
    /// Registry / marker / `jack_get_client_pid`; None for an external
    /// endpoint the server would not identify.
    pub pid: Option<u32>,
    pub kind: NodeKind,
    /// Registry or marker only.
    pub version: Option<String>,
    /// Registry only ("jack" | "wasapi").
    pub backend: Option<String>,
}

/// One port endpoint of an edge: a node index + the port's SHORT name
/// ("in3" | "out0" | "midi_in"; for externals, their port label).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphPort {
    pub node: usize,
    pub short: String,
}

/// Audio vs MIDI (Law 6.3 — the UI dims/dashes MIDI behind a toggle).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EdgeKind {
    Audio,
    Midi,
}

/// One server-level port connection, direction output → input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphEdge {
    pub src: GraphPort,
    pub dst: GraphPort,
    pub kind: EdgeKind,
}

/// A whole graph read (Law 6.5: travels to the UI as `Evt::Graph`).
#[derive(Debug, Clone, PartialEq)]
pub struct GraphSnapshot {
    /// Self first, then siblings (name-sorted), then externals
    /// (name-sorted) — deterministic for pins.
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<GraphEdge>,
    pub self_client: String,
    pub taken_at_ms: u64,
}

// ── reader-facing observation facts (pure data; jack.rs fills them) ──────

/// One observed port of a slooper client (Law 6.1 enumerates the ports of
/// self + verified siblings only — externals are never enumerated).
#[derive(Debug, Clone)]
pub struct ObsPort {
    pub short: String,
    /// PortFlags::IS_OUTPUT (direction source for Law 6.1).
    pub is_output: bool,
    /// Port type is midi.
    pub midi: bool,
    /// Remote endpoint FULL names ("client:port"), from
    /// `Port::get_connections`.
    pub conns: Vec<String>,
}

/// One identity-verified slooper client (self or sibling — Law 5.4's
/// registry/marker checks are the reader's job; the builder classifies by
/// name against [`ObsGraph::self_client`]).
#[derive(Debug, Clone)]
pub struct ObsClient {
    pub name: String,
    pub pid: Option<u32>,
    pub version: Option<String>,
    pub backend: Option<String>,
    pub ports: Vec<ObsPort>,
}

/// What one graph read observed. `hidden` carries the disabled-device
/// client set (Law 6.2; None = cannot determine → show everything, the
/// `port_visible` law). `external_pids` fills [`GraphNode::pid`] for
/// externals via `jack_get_client_pid` (weak symbol; absent on servers
/// that do not export it).
#[derive(Debug, Clone, Default)]
pub struct ObsGraph {
    pub self_client: String,
    /// Self + verified siblings, in ANY order (the builder sorts).
    pub clients: Vec<ObsClient>,
    pub hidden: Option<HashSet<String>>,
    pub external_pids: HashMap<String, u32>,
    pub taken_at_ms: u64,
}

/// Split a full port name ("client:port") into (client, port).
///
/// The server's separator is ':' (pipewire-jack and stock jackd2); the
/// v216 separator flavors ('.', '/', '-') are tried IN THAT PRIORITY when
/// no ':' is present — never positionally, because client names legally
/// contain '-' ("slooper-115"). None when the name carries no separator
/// at all (malformed — skipped, never guessed).
pub fn split_endpoint(full: &str) -> Option<(&str, &str)> {
    if let Some((c, p)) = full.split_once(':') {
        if !c.is_empty() && !p.is_empty() {
            return Some((c, p));
        }
    }
    for sep in ['.', '/', '-'] {
        if let Some(i) = full.find(sep) {
            let (c, p) = (&full[..i], &full[i + sep.len_utf8()..]);
            if !c.is_empty() && !p.is_empty() {
                return Some((c, p));
            }
        }
    }
    None
}

/// Parse a marker value ("pid=<pid>;v=<version>", Law 5.4). None when the
/// value carries no parsable pid — the marker's PRESENCE is what verifies
/// identity; the payload is metadata only.
pub fn parse_marker(value: &str) -> Option<(u32, String)> {
    let mut pid = None;
    let mut ver = None;
    for part in value.split(';') {
        if let Some(p) = part.strip_prefix("pid=") {
            pid = p.trim().parse().ok();
        } else if let Some(v) = part.strip_prefix("v=") {
            let v = v.trim();
            if !v.is_empty() {
                ver = Some(v.to_string());
            }
        }
    }
    Some((pid?, ver.unwrap_or_default()))
}

// ── the pure builder (§ 6) ────────────────────────────────────────────────

type EdgeKey = (String, String, String, String);

/// Laws 8.1/8.2 as ONE pure decision (so the pins prove the cadence
/// without a server): should the manager read the graph on this idle
/// tick? Closed window → never (zero reads, Law 8.1). Open → on a FORCED
/// read (window just opened / Refresh button — user-paced) or once
/// `interval_ms` has elapsed since the last read. The cap is hard: a
/// registration storm (`ports_dirty` drains, v224) never reads faster
/// than the interval — the drain is subsumed by the next ≤ 1 s read,
/// which rebuilds the whole graph anyway (latest-wins, the v224
/// coalescing law). The interval doubles as the safety net for servers
/// whose third-party link notifications are unverified (JACK2).
pub fn graph_read_due(
    watching: bool,
    forced: bool,
    now_ms: u64,
    last_ms: u64,
    interval_ms: u64,
) -> bool {
    watching && (forced || now_ms.saturating_sub(last_ms) >= interval_ms)
}

/// Build the whole snapshot from one observation (fixture lists in,
/// snapshot out — no server, no IO, no jack vocabulary).
pub fn build_snapshot(obs: &ObsGraph) -> GraphSnapshot {
    let hidden = obs.hidden.as_ref();
    let visible = |client: &str| match hidden {
        Some(set) => !set.contains(client),
        None => true,
    };

    // Slooper-node candidates: visible self + verified siblings. Order is
    // normalized here (self first, then name) so the snapshot is
    // deterministic no matter how the reader enumerated.
    let mut slooper: Vec<&ObsClient> = obs
        .clients
        .iter()
        .filter(|c| visible(&c.name))
        .collect();
    slooper.sort_by(|a, b| {
        let ka = a.name == obs.self_client;
        let kb = b.name == obs.self_client;
        kb.cmp(&ka).then_with(|| a.name.cmp(&b.name))
    });
    let slooper_names: HashSet<&str> = slooper.iter().map(|c| c.name.as_str()).collect();

    // (client, short) -> midi flag, for the Law 6.3 classification of an
    // endpoint that belongs to a slooper client.
    let mut port_midi: HashMap<(&str, &str), bool> = HashMap::new();
    for c in &slooper {
        for p in &c.ports {
            port_midi.insert(
                (c.name.as_str(), p.short.as_str()),
                p.midi || p.short == MIDI_PORT_SHORT,
            );
        }
    }

    // Phase 1 — edges as deduped keys (Law 6.1). A link observed from BOTH
    // endpoints normalizes to the SAME (src, dst) pair because direction
    // always comes from the OUTPUT side's flags; the kind is OR-ed so
    // either side's midi knowledge wins.
    let mut edges: HashMap<EdgeKey, bool> = HashMap::new(); // value: is-midi
    for c in &slooper {
        for p in &c.ports {
            let p_midi = p.midi || p.short == MIDI_PORT_SHORT;
            for conn in &p.conns {
                let Some((c2, s2)) = split_endpoint(conn) else {
                    continue;
                };
                if !visible(c2) {
                    continue; // Law 6.2: never show a hidden client's wire
                }
                // Direction from the OUTPUT side (Law 6.1).
                let (src_c, src_s, dst_c, dst_s) = if p.is_output {
                    (c.name.as_str(), p.short.as_str(), c2, s2)
                } else {
                    (c2, s2, c.name.as_str(), p.short.as_str())
                };
                if src_c == dst_c && src_s == dst_s {
                    continue; // degenerate self-loop: not a wire
                }
                let midi = p_midi
                    || s2 == MIDI_PORT_SHORT
                    || port_midi.get(&(c2, s2)).copied().unwrap_or(false);
                let key = (
                    src_c.to_string(),
                    src_s.to_string(),
                    dst_c.to_string(),
                    dst_s.to_string(),
                );
                *edges.entry(key).or_insert(false) |= midi;
            }
        }
    }

    // Phase 2 — nodes: self/siblings in the normalized order, then
    // externals (name-sorted) discovered from the edge keys.
    let mut nodes: Vec<GraphNode> = Vec::new();
    let mut node_of: HashMap<(&str, &str), usize> = HashMap::new();
    for c in &slooper {
        let kind = if c.name == obs.self_client {
            NodeKind::Self_
        } else {
            NodeKind::Sibling
        };
        let idx = nodes.len();
        nodes.push(GraphNode {
            client: c.name.clone(),
            pid: c.pid,
            kind,
            version: c.version.clone(),
            backend: c.backend.clone(),
        });
        for p in &c.ports {
            node_of.insert((c.name.as_str(), p.short.as_str()), idx);
        }
    }
    let mut externals: Vec<String> = Vec::new();
    for (src_c, _, dst_c, _) in edges.keys() {
        for c in [src_c, dst_c] {
            if !slooper_names.contains(c.as_str()) && !externals.iter().any(|e| e == c) {
                externals.push(c.clone());
            }
        }
    }
    externals.sort();
    for name in &externals {
        nodes.push(GraphNode {
            client: name.clone(),
            pid: obs.external_pids.get(name).copied(),
            kind: NodeKind::External,
            version: None,
            backend: None,
        });
    }
    // External endpoint labels: every (external client, short) pair the
    // edges mention maps to that client's external node.
    for (src_c, src_s, dst_c, dst_s) in edges.keys() {
        for (c, s) in [(src_c.as_str(), src_s.as_str()), (dst_c.as_str(), dst_s.as_str())] {
            if !slooper_names.contains(c) {
                if let Some(pos) = externals.iter().position(|e| e == c) {
                    node_of.entry((c, s)).or_insert(slooper.len() + pos);
                }
            }
        }
    }

    // Phase 3 — remap keys to node indices + deterministic sort. An
    // endpoint naming a slooper client whose port was NOT enumerated (a
    // read race) drops the edge: the next read (<= 1 s) carries it.
    let mut keyed: Vec<(EdgeKey, GraphEdge)> = Vec::with_capacity(edges.len());
    for (key, midi) in &edges {
        let Some(&si) = node_of.get(&(key.0.as_str(), key.1.as_str())) else {
            continue; // unreachable: every key endpoint got a node above
        };
        let Some(&di) = node_of.get(&(key.2.as_str(), key.3.as_str())) else {
            continue;
        };
        keyed.push((
            key.clone(),
            GraphEdge {
                src: GraphPort {
                    node: si,
                    short: key.1.clone(),
                },
                dst: GraphPort {
                    node: di,
                    short: key.3.clone(),
                },
                kind: if *midi { EdgeKind::Midi } else { EdgeKind::Audio },
            },
        ));
    }
    keyed.sort_by(|a, b| {
        (
            a.1.src.node,
            a.1.src.short.as_str(),
            a.1.dst.node,
            a.1.dst.short.as_str(),
        )
            .cmp(&(
                b.1.src.node,
                b.1.src.short.as_str(),
                b.1.dst.node,
                b.1.dst.short.as_str(),
            ))
    });

    GraphSnapshot {
        nodes,
        edges: keyed.into_iter().map(|(_, e)| e).collect(),
        self_client: obs.self_client.clone(),
        taken_at_ms: obs.taken_at_ms,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn port(short: &str, is_output: bool, midi: bool, conns: &[&str]) -> ObsPort {
        ObsPort {
            short: short.to_string(),
            is_output,
            midi,
            conns: conns.iter().map(|s| s.to_string()).collect(),
        }
    }

    fn client(name: &str, pid: Option<u32>, ports: Vec<ObsPort>) -> ObsClient {
        ObsClient {
            name: name.to_string(),
            pid,
            version: Some("0.22.0".into()),
            backend: Some("jack".into()),
            ports,
        }
    }

    fn obs(self_client: &str, clients: Vec<ObsClient>) -> ObsGraph {
        ObsGraph {
            self_client: self_client.to_string(),
            clients,
            hidden: None,
            external_pids: HashMap::new(),
            taken_at_ms: 1234,
        }
    }

    /// The three-instance acceptance fixture: self + one sibling patched
    /// both ways (out0→in0 and out1→in1) + an external source into in1's
    /// sibling... kept minimal here; the full-featured pins follow.
    #[test]
    fn v298_igraph_two_instances_exact_snapshot() {
        let o = obs(
            "slooper",
            vec![
                // sibling listed FIRST on purpose: the builder must still
                // order self-first.
                client(
                    "slooper-115",
                    Some(222),
                    vec![
                        port("in0", false, false, &["slooper:out0"]),
                        port("out1", true, false, &["slooper:in1"]),
                        port("midi_in", false, true, &[]),
                    ],
                ),
                client(
                    "slooper",
                    Some(111),
                    vec![
                        port("in1", false, false, &["slooper-115:out1"]),
                        port("out0", true, false, &["slooper-115:in0"]),
                        port("midi_in", false, true, &[]),
                    ],
                ),
            ],
        );
        let snap = build_snapshot(&o);
        assert_eq!(snap.self_client, "slooper");
        assert_eq!(snap.taken_at_ms, 1234);
        assert_eq!(
            snap.nodes
                .iter()
                .map(|n| (n.client.as_str(), n.kind, n.pid))
                .collect::<Vec<_>>(),
            vec![
                ("slooper", NodeKind::Self_, Some(111)),
                ("slooper-115", NodeKind::Sibling, Some(222)),
            ],
            "self first, then siblings; identity facts ride along"
        );
        assert_eq!(
            snap.edges
                .iter()
                .map(|e| (
                    e.src.node,
                    e.src.short.as_str(),
                    e.dst.node,
                    e.dst.short.as_str(),
                    e.kind
                ))
                .collect::<Vec<_>>(),
            vec![
                (0, "out0", 1, "in0", EdgeKind::Audio),
                (1, "out1", 0, "in1", EdgeKind::Audio),
            ],
            "exact node/edge snapshot, output→input direction"
        );
        assert_eq!(snap.nodes[0].version.as_deref(), Some("0.22.0"));
        assert_eq!(snap.nodes[1].backend.as_deref(), Some("jack"));
    }

    #[test]
    fn v298_igraph_single_instance_empty_peers() {
        let o = obs(
            "slooper",
            vec![client(
                "slooper",
                Some(7),
                vec![
                    port("in0", false, false, &[]),
                    port("out0", true, false, &[]),
                    port("midi_in", false, true, &[]),
                ],
            )],
        );
        let snap = build_snapshot(&o);
        assert_eq!(snap.nodes.len(), 1);
        assert_eq!(snap.nodes[0].kind, NodeKind::Self_);
        assert!(snap.edges.is_empty(), "single instance -> no edges");
    }

    #[test]
    fn v298_igraph_external_endpoint_node() {
        let mut o = obs(
            "slooper",
            vec![client(
                "slooper",
                Some(7),
                vec![port("out0", true, false, &["Midi-Bridge:capture_1"])],
            )],
        );
        o.external_pids
            .insert("Midi-Bridge".to_string(), 1665);
        let snap = build_snapshot(&o);
        assert_eq!(
            snap.nodes
                .iter()
                .map(|n| (n.client.as_str(), n.kind, n.pid))
                .collect::<Vec<_>>(),
            vec![
                ("slooper", NodeKind::Self_, Some(7)),
                ("Midi-Bridge", NodeKind::External, Some(1665)),
            ],
            "externals enter ONLY as edge endpoints, pid from the weak symbol"
        );
        assert_eq!(
            snap.edges
                .iter()
                .map(|e| (
                    e.src.node,
                    e.src.short.as_str(),
                    e.dst.node,
                    e.dst.short.as_str()
                ))
                .collect::<Vec<_>>(),
            vec![(0, "out0", 1, "capture_1")]
        );
    }

    #[test]
    fn v298_igraph_name_lookalike_stays_external() {
        // Law 5.6: "sloppertv:out0" — named like a slooper, verified by
        // NEITHER registry nor marker -> External, never promoted.
        let o = obs(
            "slooper",
            vec![client(
                "slooper",
                Some(7),
                vec![port("in0", false, false, &["sloppertv:out0"])],
            )],
        );
        let snap = build_snapshot(&o);
        let tv = snap
            .nodes
            .iter()
            .find(|n| n.client == "sloppertv")
            .expect("lookalike appears as an endpoint node");
        assert_eq!(tv.kind, NodeKind::External);
        assert_eq!(tv.pid, None, "no identity facts without verification");
        assert_eq!(tv.version, None);
    }

    #[test]
    fn v298_igraph_hidden_clients_law_6_2() {
        let mut hidden = HashSet::new();
        hidden.insert("disabled-card".to_string());
        let mut o = obs(
            "slooper",
            vec![
                client(
                    "slooper",
                    Some(7),
                    vec![
                        port("out0", true, false, &["disabled-card:playback_FL"]),
                        port("out1", true, false, &["real-ext:cap"]),
                    ],
                ),
                client(
                    "disabled-card",
                    Some(9),
                    vec![port("in0", false, false, &["slooper:out0"])],
                ),
            ],
        );
        o.hidden = Some(hidden);
        let snap = build_snapshot(&o);
        assert!(
            !snap.nodes.iter().any(|n| n.client == "disabled-card"),
            "hidden client's node never appears"
        );
        assert!(
            snap.edges
                .iter()
                .all(|e| snap.nodes[e.dst.node].client != "disabled-card"
                    && snap.nodes[e.src.node].client != "disabled-card"),
            "no wire to a hidden client"
        );
        assert_eq!(snap.edges.len(), 1, "only the visible external edge");
    }

    #[test]
    fn v298_igraph_midi_edge_kind_law_6_3() {
        let o = obs(
            "slooper",
            vec![client(
                "slooper",
                Some(7),
                vec![port("midi_in", false, true, &["seq24:midi_out"])],
            )],
        );
        let snap = build_snapshot(&o);
        assert_eq!(snap.edges.len(), 1);
        let e = &snap.edges[0];
        assert_eq!(e.kind, EdgeKind::Midi, "midi_in endpoint -> Midi edge");
        // Direction: the external midi_out is the SOURCE.
        assert_eq!(e.src.short, "midi_out");
        assert_eq!(e.dst.short, "midi_in");
        assert_eq!(snap.nodes[e.src.node].kind, NodeKind::External);
        assert_eq!(snap.nodes[e.dst.node].kind, NodeKind::Self_);
    }

    #[test]
    fn v298_igraph_dedupe_both_sides_law_6_1() {
        // The same link listed from BOTH endpoints must yield ONE edge.
        let o = obs(
            "slooper",
            vec![
                client(
                    "slooper",
                    Some(7),
                    vec![port("out0", true, false, &["slooper-2:in0"])],
                ),
                client(
                    "slooper-2",
                    Some(8),
                    vec![port("in0", false, false, &["slooper:out0"])],
                ),
            ],
        );
        let snap = build_snapshot(&o);
        assert_eq!(snap.edges.len(), 1, "one link, two observations, one edge");
        let e = &snap.edges[0];
        assert_eq!(e.src.short, "out0");
        assert_eq!(e.dst.short, "in0");
    }

    /// A degenerate port listed as connected to ITSELF is not a wire
    /// (guard in phase 1) — it must produce no edge.
    #[test]
    fn v298_igraph_self_loop_is_not_a_wire() {
        let o = obs(
            "slooper",
            vec![client(
                "slooper",
                Some(7),
                vec![port("out0", true, false, &["slooper:out0"])],
            )],
        );
        let snap = build_snapshot(&o);
        assert!(snap.edges.is_empty(), "self-loop dropped: {:?}", snap.edges);
        assert_eq!(snap.nodes.len(), 1);
    }

    #[test]
    fn v298_igraph_stale_sibling_vanishes_law_5_5() {
        let full = obs(
            "slooper",
            vec![
                client(
                    "slooper",
                    Some(7),
                    vec![port("out0", true, false, &["slooper-2:in0"])],
                ),
                client("slooper-2", Some(8), vec![port("in0", false, false, &[])]),
            ],
        );
        assert_eq!(build_snapshot(&full).nodes.len(), 2);
        // The sibling's client died: the next WHOLE rebuild carries only
        // what the server still shows — no tombstone, no stale node.
        let after = obs(
            "slooper",
            vec![client(
                "slooper",
                Some(7),
                vec![port("out0", true, false, &[])],
            )],
        );
        let snap = build_snapshot(&after);
        assert_eq!(snap.nodes.len(), 1);
        assert!(snap.edges.is_empty());
        // A read race (endpoint names a slooper client whose port was not
        // enumerated) drops the edge instead of inventing a node.
        let race = obs(
            "slooper",
            vec![client(
                "slooper",
                Some(7),
                vec![port("out0", true, false, &["slooper:in9"])],
            )],
        );
        let snap = build_snapshot(&race);
        assert_eq!(snap.nodes.len(), 1, "no phantom node for an unenumerated port");
        assert!(snap.edges.is_empty(), "raced edge drops, next read carries it");
    }

    #[test]
    fn v298_igraph_order_deterministic() {
        // Shuffled client + conn order must produce the IDENTICAL snapshot
        // (pins and the UI rely on node order: self, siblings, externals).
        let a = obs(
            "slooper",
            vec![
                client(
                    "slooper",
                    Some(7),
                    vec![
                        port("out0", true, false, &["ext-b:x", "ext-a:y"]),
                        port("out1", true, false, &[]),
                    ],
                ),
                client(
                    "slooper-1",
                    Some(8),
                    vec![port("in0", false, false, &["slooper:out1"])],
                ),
            ],
        );
        let b = obs(
            "slooper",
            vec![
                client(
                    "slooper-1",
                    Some(8),
                    vec![port("in0", false, false, &["slooper:out1"])],
                ),
                client(
                    "slooper",
                    Some(7),
                    vec![
                        port("out1", true, false, &[]),
                        port("out0", true, false, &["ext-a:y", "ext-b:x"]),
                    ],
                ),
            ],
        );
        let sa = build_snapshot(&a);
        let sb = build_snapshot(&b); // shuffled client + conn order
        assert_eq!(sa, sb, "enumeration order never leaks into the snapshot");
        assert_eq!(
            sa.nodes.iter().map(|n| n.client.as_str()).collect::<Vec<_>>(),
            vec!["slooper", "slooper-1", "ext-a", "ext-b"],
            "self, siblings, externals — each name-sorted"
        );
        assert_eq!(
            sa.edges
                .iter()
                .map(|e| (e.src.node, e.src.short.as_str()))
                .collect::<Vec<_>>(),
            vec![(0, "out0"), (0, "out0"), (0, "out1")],
            "stable edge order"
        );
    }

    #[test]
    fn v298_igraph_marker_parse_law_5_4() {
        assert_eq!(
            parse_marker("pid=4242;v=0.22.0"),
            Some((4242, "0.22.0".to_string()))
        );
        assert_eq!(parse_marker("pid=1;v="), Some((1, String::new())));
        assert_eq!(parse_marker("pid=abc;v=1"), None, "no pid -> not parsable");
        assert_eq!(parse_marker("garbage"), None);
        // The marker KEY is the frozen contract string (spike 4).
        assert_eq!(MARKER_KEY, "https://slooper.app/ns#instance");
        assert_eq!(MIDI_PORT_SHORT, "midi_in");
    }

    #[test]
    fn v298_igraph_split_endpoint_separators() {
        assert_eq!(split_endpoint("slooper-115:out0"), Some(("slooper-115", "out0")));
        assert_eq!(split_endpoint("slooper-115.out0"), Some(("slooper-115", "out0")));
        assert_eq!(split_endpoint("a/b:in0"), Some(("a/b", "in0")));
        assert_eq!(split_endpoint("nosep"), None, "malformed: skipped, never guessed");
        assert_eq!(split_endpoint(":out0"), None);
        assert_eq!(split_endpoint("slooper:"), None);
    }

    /// R12 / Laws 8.1+8.2: the cadence decision, exhaustively.
    #[test]
    fn v298_igraph_watch_gating_cadence() {
        const I: u64 = 1000;
        // Law 8.1: closed window = zero reads, no matter what.
        assert!(!graph_read_due(false, false, 10_000, 0, I));
        assert!(!graph_read_due(false, true, 10_000, 0, I), "even a forced read");
        // Open + forced (window just opened / Refresh): immediate.
        assert!(graph_read_due(true, true, 5, 5, I));
        // Open, not forced: held under the interval (the 1 s cap)...
        assert!(!graph_read_due(true, false, 1999, 1000, I));
        assert!(!graph_read_due(true, false, 1000, 1000, I));
        // ...and fires once the interval has elapsed (the safety net).
        assert!(graph_read_due(true, false, 2000, 1000, I));
        // A clock that appears to run backwards never reads early.
        assert!(!graph_read_due(true, false, 10, 5000, I));
    }

    /// Strip `//`-prefixed lines (active-call helper — the W12e law: a
    /// needle surviving inside a COMMENT must not satisfy a wiring pin).
    fn active(src: &str) -> String {
        src.lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// R11 / Law 8.4: the graph reader is MANAGER-THREAD ONLY. Its entry
    /// points are called from exactly the idle tick and never from the
    /// RT process callback (`impl ProcessHandler for JackProc`), the
    /// notification handler (`impl NotificationHandler for Notif`) or
    /// the engine core. Needles concat-split (self-satisfaction law).
    #[test]
    fn v298_igraph_reader_off_rt_wiring() {
        let jack = active(include_str!("audio/jack.rs"));
        let call = concat!("read_", "graph(c.as_client(), tx)");
        assert_eq!(
            jack.matches(call).count(),
            1,
            "exactly one production read site (the idle tick)"
        );
        // The RT callback + the notify thread must not touch the reader.
        for (anchor, end) in [
            ("impl ProcessHandler for JackProc {", "struct JackIo"),
            ("impl NotificationHandler for Notif {", "struct RawPorts"),
        ] {
            let s = jack.find(anchor).expect("anchor present");
            let e = jack[s..].find(end).expect("end anchor present");
            let body = &jack[s..s + e];
            for banned in [
                concat!("read_", "graph"),
                concat!("observe_", "graph"),
                concat!("instances", "::"),
                concat!("read_marker", "_raw"),
            ] {
                assert!(
                    !body.contains(banned),
                    "`{banned}` reachable from {anchor} — RT/notify thread must stay graph-free"
                );
            }
        }
        // The engine core never mentions the feature either.
        let core = active(include_str!("audio/mod.rs"));
        let cut = core.find("\n#[cfg(test)]").unwrap_or(core.len());
        let core = &core[..cut];
        let rt = core
            .find("pub fn process_block(")
            .expect("process_block present");
        let rt_end = core[rt..].find("\n    }\n").expect("end of process_block");
        assert!(
            !core[rt..rt + rt_end].contains("igraph"),
            "the RT block must never see the graph feature"
        );
    }

    /// R12: the watch plumbing — the manager arm routes both commands to
    /// the session hooks, the JACK session OVERRIDES them (the trait
    /// default is a no-op for backends without a server graph), the idle
    /// tick gates the read on the pure rule, and the registry write has
    /// ONE call site shared by first boot and every v118 rebuild.
    #[test]
    fn v298_igraph_watch_gating_wiring() {
        let m = active(include_str!("audio/mod.rs"));
        assert!(
            m.contains("Ok(Cmd::SetGraphWatch(on)) => session.set_graph_watch(on, evt_tx),"),
            "manager loop must route SetGraphWatch to the session hook"
        );
        assert!(
            m.contains("Ok(Cmd::GraphRead) => session.graph_read(evt_tx),"),
            "manager loop must route GraphRead to the session hook"
        );
        assert!(
            m.contains("fn set_graph_watch(&mut self, _on: bool, _tx: &EvtTx) {}")
                && m.contains("fn graph_read(&mut self, _tx: &EvtTx) {}"),
            "trait defaults are no-ops (WASAPI degraded view = IGRAPH-3)"
        );
        let j = active(include_str!("audio/jack.rs"));
        assert!(
            j.contains("fn set_graph_watch(&mut self, on: bool, _tx: &EvtTx) {")
                && j.contains("fn graph_read(&mut self, _tx: &EvtTx) {"),
            "the JACK session overrides both hooks"
        );
        assert_eq!(
            j.matches(concat!("crate::igraph::graph_read_", "due(")).count(),
            1,
            "the idle tick gates the read on the ONE pure rule"
        );
        assert_eq!(
            j.matches(concat!("announce_", "identity(a.as_client())")).count(),
            1,
            "registry+marker announce has ONE call site (first boot AND rebuild share bring_up)"
        );
        // GraphRead never reads inline: it only arms the next tick, so the
        // 1 s cap and the closed-window gate cannot be bypassed.
        let s = j.find("fn graph_read(&mut self").unwrap();
        let body = &j[s..s + j[s..].find("\n    }\n").unwrap()];
        assert!(
            !body.contains(concat!("read_", "graph(")),
            "Refresh must arm, not read inline"
        );
    }

    /// Law 5.4: the marker + registry are set on the SAME activation path
    /// and nothing else in the production tree writes the marker key.
    #[test]
    fn v298_igraph_marker_single_writer() {
        let j = active(include_str!("audio/jack.rs"));
        assert_eq!(
            j.matches(concat!("jack_set_", "property(")).count(),
            1,
            "one marker writer"
        );
        assert_eq!(
            j.matches("crate::igraph::MARKER_KEY").count(),
            2,
            "writer + reader both use the frozen igraph constant"
        );
        assert!(
            !j.contains(concat!("slooper.app/", "ns#instance")),
            "the marker key is never a literal copy in the transport"
        );
    }
}