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
    /// v430 (ROUTE-ALL-1, additive): EVERY port this client owns, in the
    /// server's enumeration order — hardware playback/capture, MIDI
    /// bridges, app clients. Empty for an edge-only external the reader
    /// did not enumerate. The window draws the port columns from this.
    pub ports: Vec<NodePort>,
}

/// v430: what a port carries. `Other` = a server port type that is
/// neither audio nor MIDI (e.g. a PipeWire-JACK video port) — shown, never
/// mislabeled as audio.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortKind {
    Audio,
    Midi,
    Other,
}

/// v430: one enumerated port of a node (additive — [`GraphPort`] stays the
/// edge-endpoint shape). `short` is the SAME label an edge endpoint uses
/// for this port, so the UI can join them by (node, short).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodePort {
    pub short: String,
    pub is_output: bool,
    pub kind: PortKind,
    /// `PortFlags::IS_PHYSICAL` — a hardware system port.
    pub physical: bool,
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
    /// v430: `IS_PHYSICAL` (hardware system port).
    pub physical: bool,
    /// v430: neither audio nor midi (video etc.) — see [`PortKind::Other`].
    pub other_type: bool,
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
    /// v430 (ROUTE-ALL-1): every OTHER client on the server with its full
    /// port list (hardware, MIDI bridges, apps) — enumeration only
    /// (`conns` stays empty: wires are derived from the slooper side).
    /// Hidden clients may be present; the builder re-applies Law 6.2.
    pub others: Vec<ObsClient>,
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

/// v430: observation port -> model port (one place decides the kind).
/// Port lists are sorted (inputs first, then name) so enumeration order
/// never leaks into the snapshot (same determinism law as the nodes).
fn node_ports(ports: &[ObsPort]) -> Vec<NodePort> {
    let mut v: Vec<NodePort> = ports.iter().map(node_port).collect();
    v.sort_by(|a, b| (a.is_output, &a.short).cmp(&(b.is_output, &b.short)));
    v
}

fn node_port(p: &ObsPort) -> NodePort {
    NodePort {
        short: p.short.clone(),
        is_output: p.is_output,
        kind: if p.midi || p.short == MIDI_PORT_SHORT {
            PortKind::Midi
        } else if p.other_type {
            PortKind::Other
        } else {
            PortKind::Audio
        },
        physical: p.physical,
    }
}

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

    // v430: which OTHER clients get a node even with no wire. Law 6.2
    // first (hidden never appears); then the dummy rule — null/dummy
    // clients (`ports::is_dummy_client`) are noise while a real device
    // exists, but when they are ALL the host offers, showing them is the
    // honest picture (mirrors `io_dummy_only`), so the window is never
    // blank on a fully-disabled host.
    let other_vis: Vec<&ObsClient> = obs
        .others
        .iter()
        .filter(|c| visible(&c.name) && !slooper_names.contains(c.name.as_str()))
        .collect();
    let any_real = other_vis
        .iter()
        .any(|c| !crate::ports::is_dummy_client(&c.name));
    let other_shown: Vec<&ObsClient> = other_vis
        .iter()
        .copied()
        .filter(|c| !any_real || !crate::ports::is_dummy_client(&c.name))
        .collect();
    let other_ports = |name: &str| -> Vec<NodePort> {
        // Searches ALL visible others: a wired-but-dummy client is still
        // an edge node and keeps its ports.
        other_vis
            .iter()
            .find(|c| c.name == name)
            .map(|c| node_ports(&c.ports))
            .unwrap_or_default()
    };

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
            ports: node_ports(&c.ports),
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
    for c in &other_shown {
        if !externals.iter().any(|e| e == &c.name) {
            externals.push(c.name.clone());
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
            ports: other_ports(name),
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

// ── v438 (ROUTE-ALL-W): the Windows endpoint feed ─────────────────────────
//
// WASAPI shared mode has no server graph (docs/INTER-INSTANCE.md § 10), so
// there are no wires to read — but the devices Windows reports ARE a fact
// the window can show. `wasapi_obs` turns the endpoint/WinMM enumeration
// (plain strings + channel counts, pure) into the SAME [`ObsGraph`] the JACK
// reader fills, so `build_snapshot` and the one snapshot transport stay the
// only path. Wiring is not observable here: the snapshot carries zero edges
// and the window says so.

/// Node-name prefixes of the four endpoint classes (a render and a capture
/// endpoint can share one friendly name, node names must stay unique).
pub(crate) const EP_PLAYBACK: &str = "Out: ";
pub(crate) const EP_CAPTURE: &str = "In: ";
pub(crate) const EP_MIDI_IN: &str = "MIDI in: ";
pub(crate) const EP_MIDI_OUT: &str = "MIDI out: ";

/// Port short names of one endpoint: mono -> `["ch1"]`, stereo ->
/// `["L","R"]` (the labels the AUDIO PORTS list uses), wider -> `ch1..chN`.
fn endpoint_shorts(ch: u16) -> Vec<String> {
    match ch {
        0 | 1 => vec!["ch1".to_string()],
        2 => vec!["L".to_string(), "R".to_string()],
        n => (1..=n).map(|i| format!("ch{i}")).collect(),
    }
}

/// What one Windows enumeration yields (pure strings; the WinMM/WASAPI
/// calls that fill it live in `audio/wasapi.rs`).
#[derive(Debug, Clone, Default)]
pub struct WinEndpoints {
    /// `(label, channels)` per ACTIVE render endpoint.
    pub render: Vec<(String, u16)>,
    /// `(label, channels)` per ACTIVE capture endpoint.
    pub capture: Vec<(String, u16)>,
    /// WinMM MIDI input device labels.
    pub midi_in: Vec<String>,
    /// WinMM MIDI output device labels.
    pub midi_out: Vec<String>,
}

/// Build one observation from the Windows enumeration. A playback endpoint
/// is a SINK (its ports are inputs); a capture endpoint / MIDI input device
/// is a SOURCE (outputs).
pub fn wasapi_obs(
    self_client: &str,
    pid: u32,
    version: &str,
    ep: &WinEndpoints,
    taken_at_ms: u64,
) -> ObsGraph {
    let audio = |pfx: &str, label: &str, ch: u16, is_output: bool| ObsClient {
        name: format!("{pfx}{label}"),
        pid: None,
        version: None,
        backend: None,
        ports: endpoint_shorts(ch)
            .into_iter()
            .map(|short| ObsPort {
                short,
                is_output,
                midi: false,
                physical: true,
                other_type: false,
                conns: Vec::new(),
            })
            .collect(),
    };
    let midi = |pfx: &str, label: &str, is_output: bool| ObsClient {
        name: format!("{pfx}{label}"),
        pid: None,
        version: None,
        backend: None,
        ports: vec![ObsPort {
            short: "midi".to_string(),
            is_output,
            midi: true,
            physical: true,
            other_type: false,
            conns: Vec::new(),
        }],
    };
    let mut others: Vec<ObsClient> = Vec::new();
    others.extend(ep.render.iter().map(|(l, c)| audio(EP_PLAYBACK, l, *c, false)));
    others.extend(ep.capture.iter().map(|(l, c)| audio(EP_CAPTURE, l, *c, true)));
    others.extend(ep.midi_in.iter().map(|l| midi(EP_MIDI_IN, l, true)));
    others.extend(ep.midi_out.iter().map(|l| midi(EP_MIDI_OUT, l, false)));
    ObsGraph {
        self_client: self_client.to_string(),
        clients: vec![ObsClient {
            name: self_client.to_string(),
            pid: Some(pid),
            version: Some(version.to_string()),
            backend: Some("wasapi".to_string()),
            ports: Vec::new(),
        }],
        others,
        hidden: None,
        external_pids: HashMap::new(),
        taken_at_ms,
    }
}

/// One heading of the Windows device list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceGroup {
    pub title: &'static str,
    /// `(display name, detail)` — detail is "2 ch" for audio, "" for MIDI.
    pub items: Vec<(String, String)>,
}

/// Group a snapshot's external (device) nodes by what they ARE, from their
/// ports — never from a name guess: audio sinks, audio sources, MIDI
/// sources (inputs to slooper), MIDI sinks. Always four groups in a fixed
/// order, empty ones included, so the window can say "none" per class.
pub fn device_groups(snap: &GraphSnapshot) -> Vec<DeviceGroup> {
    let mut g = [
        DeviceGroup { title: "Playback devices (audio out)", items: Vec::new() },
        DeviceGroup { title: "Capture devices (audio in)", items: Vec::new() },
        DeviceGroup { title: "MIDI inputs", items: Vec::new() },
        DeviceGroup { title: "MIDI outputs", items: Vec::new() },
    ];
    for n in snap.nodes.iter().filter(|n| n.kind == NodeKind::External) {
        let Some(first) = n.ports.first() else {
            continue;
        };
        let idx = match (first.kind, first.is_output) {
            (PortKind::Audio, false) => 0,
            (PortKind::Audio, true) => 1,
            (PortKind::Midi, true) => 2,
            (PortKind::Midi, false) => 3,
            (PortKind::Other, _) => continue,
        };
        let name = [EP_PLAYBACK, EP_CAPTURE, EP_MIDI_IN, EP_MIDI_OUT]
            .iter()
            .find_map(|p| n.client.strip_prefix(p))
            .unwrap_or(&n.client)
            .to_string();
        let detail = if first.kind == PortKind::Audio {
            format!("{} ch", n.ports.len())
        } else {
            String::new()
        };
        g[idx].items.push((name, detail));
    }
    g.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn port(short: &str, is_output: bool, midi: bool, conns: &[&str]) -> ObsPort {
        ObsPort {
            short: short.to_string(),
            is_output,
            midi,
            physical: false,
            other_type: false,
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
            others: Vec::new(),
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

    fn oport(short: &str, is_output: bool, midi: bool, physical: bool) -> ObsPort {
        ObsPort {
            short: short.to_string(),
            is_output,
            midi,
            physical,
            other_type: false,
            conns: Vec::new(),
        }
    }

    /// v430 (ROUTE-ALL-1) fixture: 1 slooper + 2 hardware cards + 1 app
    /// client + a MIDI bridge, NONE of them wired to slooper — all appear
    /// as External nodes with every port, correct direction / kind.
    fn route_all_fixture() -> ObsGraph {
        let mut o = obs(
            "slooper",
            vec![client(
                "slooper",
                Some(7),
                vec![port("out0", true, false, &[]), port("in0", false, false, &[])],
            )],
        );
        o.others = vec![
            client(
                "alsa_output.usb-MOTU_M2.Line",
                None,
                vec![
                    oport("playback_FL", false, false, true),
                    oport("playback_FR", false, false, true),
                    oport("monitor_FL", true, false, true),
                ],
            ),
            client(
                "alsa_input.usb-Scarlett.Mic1",
                None,
                vec![oport("capture_FL", true, false, true)],
            ),
            client(
                "Firefox",
                None,
                vec![oport("out_0", true, false, false), oport("in_0", false, false, false)],
            ),
            client(
                "Midi-Bridge",
                None,
                vec![
                    oport("M2: MIDI 1 (capture)", true, true, true),
                    oport("M2: MIDI 1 (playback)", false, true, true),
                ],
            ),
        ];
        o
    }

    #[test]
    fn v430_route_all_every_client_and_port_appears() {
        let snap = build_snapshot(&route_all_fixture());
        let names: Vec<(&str, NodeKind)> =
            snap.nodes.iter().map(|n| (n.client.as_str(), n.kind)).collect();
        assert_eq!(
            names,
            vec![
                ("slooper", NodeKind::Self_),
                ("Firefox", NodeKind::External),
                ("Midi-Bridge", NodeKind::External),
                ("alsa_input.usb-Scarlett.Mic1", NodeKind::External),
                ("alsa_output.usb-MOTU_M2.Line", NodeKind::External),
            ],
            "unwired devices/apps are nodes too, externals name-sorted"
        );
        assert!(snap.edges.is_empty(), "display only: no wire invented");
        let find = |c: &str| snap.nodes.iter().find(|n| n.client == c).unwrap();
        let line = find("alsa_output.usb-MOTU_M2.Line");
        assert_eq!(line.ports.len(), 3);
        let fl = line.ports.iter().find(|p| p.short == "playback_FL").unwrap();
        assert!(!fl.is_output && fl.kind == PortKind::Audio && fl.physical);
        let mon = line.ports.iter().find(|p| p.short == "monitor_FL").unwrap();
        assert!(mon.is_output, "a sink's monitor is an OUTPUT port");
        let mic = find("alsa_input.usb-Scarlett.Mic1");
        assert!(mic.ports[0].is_output && mic.ports[0].physical);
        let app = find("Firefox");
        assert_eq!(app.ports.len(), 2);
        assert!(app.ports.iter().all(|p| !p.physical && p.kind == PortKind::Audio));
        let midi = find("Midi-Bridge");
        assert!(midi.ports.iter().all(|p| p.kind == PortKind::Midi));
        assert_eq!(midi.ports.iter().filter(|p| p.is_output).count(), 1);
        // The slooper node carries its own ports too.
        assert_eq!(find("slooper").ports.len(), 2);
        // Video-ish ports are their own kind, never mislabeled audio.
        let mut o = route_all_fixture();
        o.others[2].ports[0].other_type = true; // out_0 (Firefox)
        let s2 = build_snapshot(&o);
        let ff = s2.nodes.iter().find(|n| n.client == "Firefox").unwrap();
        let od = ff.ports.iter().find(|p| p.short == "out_0").unwrap();
        assert_eq!(od.kind, PortKind::Other);
        assert!(ff.ports.iter().filter(|p| p.kind == PortKind::Audio).count() == 1);
    }

    #[test]
    fn v430_route_all_hidden_device_law_6_2_holds() {
        let mut o = route_all_fixture();
        // A disabled card's client is in `others` (the reader may pass it)
        // and ALSO the far end of a slooper wire.
        o.others.push(client(
            "alsa_output.pci-Disabled.Hdmi",
            None,
            vec![oport("playback_FL", false, false, true)],
        ));
        o.clients[0].ports[0]
            .conns
            .push("alsa_output.pci-Disabled.Hdmi:playback_FL".into());
        o.hidden = Some(["alsa_output.pci-Disabled.Hdmi".to_string()].into());
        let snap = build_snapshot(&o);
        assert!(
            snap.nodes.iter().all(|n| !n.client.contains("Disabled")),
            "hidden client never appears as a node"
        );
        assert!(snap.edges.is_empty(), "nor as a wire end");
        // Cannot-determine (None) shows everything.
        o.hidden = None;
        let all = build_snapshot(&o);
        assert!(all.nodes.iter().any(|n| n.client.contains("Disabled")));
        assert_eq!(all.edges.len(), 1);
    }

    #[test]
    fn v430_route_all_dummy_clients_only_when_nothing_real() {
        // Real hardware present -> the null sink is noise and stays out.
        let mut o = route_all_fixture();
        o.others.push(client(
            "auto_null",
            None,
            vec![oport("playback_FL", false, false, false)],
        ));
        let snap = build_snapshot(&o);
        assert!(snap.nodes.iter().all(|n| n.client != "auto_null"));
        // Fully-disabled host: the dummy is ALL there is -> shown.
        let mut o2 = obs("slooper", vec![client("slooper", Some(7), vec![])]);
        o2.others = vec![client(
            "auto_null",
            None,
            vec![oport("playback_FL", false, false, false)],
        )];
        let s2 = build_snapshot(&o2);
        assert_eq!(s2.nodes.len(), 2);
        assert_eq!(s2.nodes[1].client, "auto_null");
        // A dummy that IS wired to slooper stays (edge endpoint rule).
        let mut o3 = route_all_fixture();
        o3.others.push(client(
            "auto_null",
            None,
            vec![oport("playback_FL", false, false, false)],
        ));
        o3.clients[0].ports[0].conns.push("auto_null:playback_FL".into());
        let s3 = build_snapshot(&o3);
        let n = s3.nodes.iter().find(|n| n.client == "auto_null").unwrap();
        assert_eq!(n.ports.len(), 1, "wired dummy keeps its enumerated ports");
        assert_eq!(s3.edges.len(), 1);
    }

    #[test]
    fn v430_route_all_wired_external_gets_ports_and_no_dup_node() {
        let mut o = route_all_fixture();
        o.clients[0].ports[0].conns.push("Firefox:in_0".into());
        let snap = build_snapshot(&o);
        assert_eq!(
            snap.nodes.iter().filter(|n| n.client == "Firefox").count(),
            1,
            "an enumerated client that is ALSO an edge endpoint is ONE node"
        );
        let ff = snap.nodes.iter().position(|n| n.client == "Firefox").unwrap();
        assert_eq!(snap.nodes[ff].ports.len(), 2);
        assert_eq!(snap.edges.len(), 1);
        assert_eq!(snap.edges[0].dst.node, ff);
        // A slooper client also listed in `others` is never duplicated.
        let mut o2 = route_all_fixture();
        o2.clients
            .push(client("slooper-2", Some(8), vec![port("out0", true, false, &[])]));
        o2.others
            .push(client("slooper-2", None, vec![oport("out0", true, false, false)]));
        let s2 = build_snapshot(&o2);
        assert_eq!(s2.nodes.iter().filter(|n| n.client == "slooper-2").count(), 1);
        assert_eq!(
            s2.nodes.iter().find(|n| n.client == "slooper-2").unwrap().kind,
            NodeKind::Sibling
        );
    }

    /// v430: the Linux reader fills `others` from the server-wide port
    /// enumeration (unique call site; needles concat-split).
    #[test]
    fn v430_route_all_reader_fills_others() {
        let jack = active(include_str!("audio/jack.rs"));
        assert_eq!(
            jack.matches(concat!("others.push(observe_", "client(")).count(),
            1,
            "the reader enumerates non-slooper clients through observe_client"
        );
        assert!(jack.contains(concat!("PortFlags::IS_", "PHYSICAL")));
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

    // ---------------- v438 (ROUTE-ALL-W) ----------------

    fn v438_endpoints() -> WinEndpoints {
        WinEndpoints {
            render: vec![("Speakers (Realtek)".into(), 2), ("Headset (X)".into(), 1)],
            capture: vec![("Headset (X)".into(), 1), ("Mic Array".into(), 4)],
            midi_in: vec!["KeyLab".into(), "KeyLab [2]".into()],
            midi_out: vec!["Microsoft GS Wavetable Synth".into()],
        }
    }

    fn v438_fixture() -> GraphSnapshot {
        build_snapshot(&wasapi_obs("slooper", 42, "0.1", &v438_endpoints(), 9))
    }

    /// Endpoint -> node mapping, exact: every endpoint is ONE node with the
    /// right direction/kind/ports, same-named render+capture endpoints stay
    /// two nodes, no wire is ever fabricated, and self leads.
    #[test]
    fn v438_route_all_windows_endpoints_map_to_nodes() {
        let s = v438_fixture();
        assert_eq!(s.nodes[0].kind, NodeKind::Self_);
        assert_eq!(s.nodes[0].backend.as_deref(), Some("wasapi"));
        assert!(s.edges.is_empty(), "WASAPI exposes no wires - never fabricate one");
        let names: Vec<&str> = s.nodes[1..].iter().map(|n| n.client.as_str()).collect();
        assert_eq!(names.len(), 7, "{names:?}");
        for want in [
            "Out: Speakers (Realtek)",
            "Out: Headset (X)",
            "In: Headset (X)",
            "In: Mic Array",
            "MIDI in: KeyLab",
            "MIDI in: KeyLab [2]",
            "MIDI out: Microsoft GS Wavetable Synth",
        ] {
            assert!(names.contains(&want), "missing {want}: {names:?}");
        }
        let get = |n: &str| s.nodes.iter().find(|x| x.client == n).unwrap();
        let sp = get("Out: Speakers (Realtek)");
        assert_eq!(sp.kind, NodeKind::External);
        let shorts: Vec<_> = sp.ports.iter().map(|p| (p.short.as_str(), p.is_output, p.kind)).collect();
        assert_eq!(shorts, vec![("L", false, PortKind::Audio), ("R", false, PortKind::Audio)]);
        assert_eq!(get("In: Headset (X)").ports.len(), 1);
        assert!(get("In: Headset (X)").ports[0].is_output, "a capture endpoint is a SOURCE");
        let mic: Vec<_> = get("In: Mic Array").ports.iter().map(|p| p.short.as_str()).collect();
        assert_eq!(mic, ["ch1", "ch2", "ch3", "ch4"]);
        let k = get("MIDI in: KeyLab");
        assert_eq!((k.ports[0].kind, k.ports[0].is_output), (PortKind::Midi, true));
        let o = get("MIDI out: Microsoft GS Wavetable Synth");
        assert_eq!((o.ports[0].kind, o.ports[0].is_output), (PortKind::Midi, false));
    }

    /// Grouping reads the PORTS (never the name) and keeps four fixed
    /// groups; an empty enumeration yields four empty groups and just self.
    #[test]
    fn v438_route_all_windows_device_groups_and_empty() {
        let g = device_groups(&v438_fixture());
        assert_eq!(g.len(), 4);
        let names = |i: usize| g[i].items.iter().map(|x| x.0.as_str()).collect::<Vec<_>>();
        assert_eq!(names(0), ["Headset (X)", "Speakers (Realtek)"]);
        assert_eq!(g[0].items[1].1, "2 ch");
        assert_eq!(names(1), ["Headset (X)", "Mic Array"]);
        assert_eq!(g[1].items[1].1, "4 ch");
        assert_eq!(names(2), ["KeyLab", "KeyLab [2]"]);
        assert_eq!(g[2].items[0].1, "");
        assert_eq!(names(3), ["Microsoft GS Wavetable Synth"]);
        let empty = build_snapshot(&wasapi_obs("slooper", 1, "0", &WinEndpoints::default(), 1));
        assert_eq!(empty.nodes.len(), 1, "only self when Windows reports nothing");
        assert!(device_groups(&empty).iter().all(|g| g.items.is_empty()));
        // grouping is by ports: a foreign-named external still lands in a group
        let mut s = v438_fixture();
        s.nodes[1].client = "weird".into();
        assert!(device_groups(&s).iter().flat_map(|g| g.items.iter()).any(|i| i.0 == "weird"));
    }
}
