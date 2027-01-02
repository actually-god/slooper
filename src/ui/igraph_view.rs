//! v301 (IGRAPH-2, card t_96fc12ea): the inter-instance routing-graph
//! WINDOW (docs/INTER-INSTANCE.md § 9). Read-only view over the frozen
//! `GraphSnapshot` the v298 engine half mirrors into `App::igraph`.
//!
//! A CHILD module of `ui` (the mcp_windows / mcp_transport precedent): the
//! window shares App's private state with the Settings button that opens
//! it — one open/close seam, one authority.
//!
//! Doctrine compliance (vault ui-design-doctrine.md):
//! - law 3 — the config row (Refresh / MIDI wires / all slots) is the
//!   window's TOP row; the canvas is below it in flow layout, never a
//!   floating band over it;
//! - law 6/7 — every tone is an existing `kit` token (zero new colour
//!   literals; the tripwire `v176_color_literal_tripwire` stays green);
//!   the few geometry consts are registered in `design_audit::GEOM_BASE`;
//! - law 8 — each tone clears 3:1 against BOTH the canvas (`KIT_BG`) and
//!   the window panel; measured by `v301_igraph_tones_clear_the_3_to_1_floor`;
//! - law 10 — the `v301_igraph_*` pins live in ui.rs tests, same commit.
//!
//! Reading A (doc § 4): the graph shows the SERVER patch between slooper
//! instances' slot ports. It NEVER labels a slot as a track (Law 6.4) —
//! the legend states the pool semantics instead.

use std::collections::BTreeMap;

use egui::{pos2, vec2, Pos2, Rect, Sense, Shape, Stroke, StrokeKind};

use super::*;
use crate::audio::{BackendKind, MAX_SLOTS};
use crate::igraph::{EdgeKind, GraphSnapshot, NodeKind};
use crate::kit;

// ── geometry (registered in design_audit::GEOM_BASE) ──────────────────────

/// One slooper instance column's width.
const COL_W: f32 = 168.0;
/// Column header band (name line + identity line).
const HEAD_H: f32 = 38.0;
/// One port row.
const ROW_H: f32 = 20.0;
/// Gap between two neighbouring columns (wires run through it).
const COL_GAP: f32 = 72.0;
/// One DEVICE/CLIENT column's width (v437: wider than an instance column —
/// hardware port names like `playback_FL` / `M2: MIDI 1 (capture)` are long).
const DEV_W: f32 = 200.0;
/// Reserved gutter beside a column that has external-client stubs.
const EXT_W: f32 = 150.0;
/// Length of the short wire to an external client's dimmed label.
const STUB_LEN: f32 = 24.0;
/// Canvas padding.
const PAD: f32 = 12.0;

/// A graph read older than this is shown as STALE (the manager reads at
/// most once per second while open, so 4 s means the reads stopped).
const STALE_AFTER_MS: u64 = 4_000;

// ── pure model ────────────────────────────────────────────────────────────

/// Which view the active backend can honestly offer (doc § 10).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GraphMode {
    /// A JACK server is the audio backend: the patch graph is observable.
    Live,
    /// WASAPI shared mode: no server-side client graph exists — sibling
    /// list + explanation only, never a fake graph.
    NoGraph,
}

/// Doc § 10: gated on the ACTIVE BACKEND being JACK, never on the OS.
fn graph_mode(os_windows: bool, kind: BackendKind) -> GraphMode {
    if os_windows && kind == BackendKind::Wasapi {
        GraphMode::NoGraph
    } else {
        GraphMode::Live
    }
}

/// One port row of a column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Row {
    pub short: String,
    pub is_out: bool,
    pub midi: bool,
}

/// Row order: inputs, outputs, then the MIDI slot; numeric within a class
/// ("in2" before "in10").
fn row_key(r: &Row) -> (u8, u32, String) {
    let n: u32 = r
        .short
        .trim_start_matches(|c: char| !c.is_ascii_digit())
        .parse()
        .unwrap_or(0);
    let class = if r.midi {
        2
    } else if r.is_out {
        1
    } else {
        0
    };
    (class, n, r.short.clone())
}

/// One slooper-instance column (externals are never columns, doc § 9.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Col {
    pub node: usize,
    pub rows: Vec<Row>,
}

fn edge_shown(kind: EdgeKind, show_midi: bool) -> bool {
    kind == EdgeKind::Audio || show_midi
}

/// Columns + rows from a snapshot. DEFAULT = only CONNECTED slots (rows
/// derive from the visible edges); `show_all` adds the fixed
/// `MAX_SLOTS`+`MAX_SLOTS`(+`midi_in`) pool of every slooper node.
pub(super) fn columns(snap: &GraphSnapshot, show_midi: bool, show_all: bool) -> Vec<Col> {
    let mut per: BTreeMap<usize, BTreeMap<String, Row>> = BTreeMap::new();
    for (i, n) in snap.nodes.iter().enumerate() {
        if n.kind != NodeKind::External {
            per.entry(i).or_default();
            if show_all {
                let m = per.get_mut(&i).unwrap();
                for s in 0..MAX_SLOTS {
                    for (pre, out) in [("in", false), ("out", true)] {
                        let short = format!("{pre}{s}");
                        m.insert(
                            short.clone(),
                            Row {
                                short,
                                is_out: out,
                                midi: false,
                            },
                        );
                    }
                }
                if show_midi {
                    m.insert(
                        crate::igraph::MIDI_PORT_SHORT.to_string(),
                        Row {
                            short: crate::igraph::MIDI_PORT_SHORT.to_string(),
                            is_out: false,
                            midi: true,
                        },
                    );
                }
            }
        }
    }
    for e in &snap.edges {
        if !edge_shown(e.kind, show_midi) {
            continue;
        }
        for (p, out) in [(&e.src, true), (&e.dst, false)] {
            let Some(n) = snap.nodes.get(p.node) else {
                continue;
            };
            if n.kind == NodeKind::External {
                continue;
            }
            per.entry(p.node).or_default().insert(
                p.short.clone(),
                Row {
                    short: p.short.clone(),
                    is_out: out,
                    midi: e.kind == EdgeKind::Midi,
                },
            );
        }
    }
    per.into_iter()
        .map(|(node, m)| {
            let mut rows: Vec<Row> = m.into_values().collect();
            rows.sort_by_key(row_key);
            Col { node, rows }
        })
        .collect()
}

/// v437 (card t_01ef5755): the DEVICE group — one column per non-slooper
/// client that exposes ports (hardware, system sinks/sources, MIDI bridges,
/// apps; the v430 snapshot lists them ALL). Audio ports always; MIDI ports
/// follow the "MIDI wires" toggle (same rule as the instance columns);
/// other port types are skipped unless a shown wire ends on them. A client
/// with nothing to show gets no column (never an empty box).
fn device_columns(snap: &GraphSnapshot, show_midi: bool) -> Vec<Col> {
    let wired = |node: usize, short: &str| {
        snap.edges.iter().any(|e| {
            edge_shown(e.kind, show_midi)
                && ((e.src.node == node && e.src.short == short)
                    || (e.dst.node == node && e.dst.short == short))
        })
    };
    let mut out = Vec::new();
    for (i, n) in snap.nodes.iter().enumerate() {
        if n.kind != NodeKind::External {
            continue;
        }
        let mut rows: Vec<Row> = n
            .ports
            .iter()
            .filter(|p| match p.kind {
                crate::igraph::PortKind::Audio => true,
                crate::igraph::PortKind::Midi => show_midi,
                crate::igraph::PortKind::Other => false,
            } || wired(i, &p.short))
            .map(|p| Row {
                short: p.short.clone(),
                is_out: p.is_output,
                midi: p.kind == crate::igraph::PortKind::Midi,
            })
            .collect();
        if rows.is_empty() {
            continue;
        }
        rows.sort_by_key(row_key);
        out.push(Col { node: i, rows });
    }
    out
}

/// Number of OTHER slooper instances in a snapshot (the empty-state test).
fn peer_count(snap: &GraphSnapshot) -> usize {
    snap.nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Sibling)
        .count()
}

/// "read 0.8 s ago" / stale marker for a snapshot (doc § 9.5).
fn age_label(taken_at_ms: u64, now_ms: u64) -> (String, bool) {
    let age = now_ms.saturating_sub(taken_at_ms);
    let s = age as f32 / 1000.0;
    if age >= STALE_AFTER_MS {
        (format!("STALE \u{2014} last read {s:.0} s ago"), true)
    } else {
        (format!("read {s:.1} s ago"), false)
    }
}

/// Elide a long external label to `max` chars with U+2026 (covered glyph).
pub(super) fn elide(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut o: String = s.chars().take(max.saturating_sub(1)).collect();
        o.push('\u{2026}');
        o
    }
}

/// One placed column (canvas-local coordinates, origin top-left).
#[derive(Debug, Clone)]
pub(super) struct Placed {
    pub col: Col,
    pub rect: Rect,
}

/// How an edge is drawn.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Geo {
    /// Between two slooper columns: cubic from an out-anchor to an in-anchor.
    Curve([Pos2; 4]),
    /// To/from an external client: short stub + dimmed label.
    Stub {
        a: Pos2,
        b: Pos2,
        label: String,
        /// Label sits LEFT of the stub (external feeds one of our inputs).
        label_left: bool,
    },
}

/// One drawn edge (index into `snap.edges`).
#[derive(Debug, Clone, PartialEq)]
pub(super) struct EdgeGeo {
    pub idx: usize,
    pub midi: bool,
    pub geo: Geo,
}

fn anchor(p: &Placed, short: &str) -> Option<Pos2> {
    let i = p.col.rows.iter().position(|r| r.short == short)?;
    let r = &p.col.rows[i];
    let y = p.rect.min.y + HEAD_H + (i as f32 + 0.5) * ROW_H;
    Some(pos2(if r.is_out { p.rect.max.x } else { p.rect.min.x }, y))
}

/// v1063 (card t_908518ec, doc § 9 law 9.3a): which side of ALL the slooper
/// instances a DEVICE column sits on. A SOURCE (more output ports than input
/// ports: capture endpoints, MIDI keyboards) goes LEFT; a sink — or a mixed
/// interface with inputs >= outputs — goes RIGHT, so signal reads left→right.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DevSide {
    Left,
    Right,
}

pub(super) fn dev_side(c: &Col) -> DevSide {
    let outs = c.rows.iter().filter(|r| r.is_out).count();
    if outs > c.rows.len() - outs {
        DevSide::Left
    } else {
        DevSide::Right
    }
}

/// Pure layout: columns left→right — source devices, then the instances
/// (Self first, the snapshot's order), then sink devices (law 9.3a) —
/// gutters reserved only beside columns that have external stubs, then the
/// edge geometry. Returns (columns, edges, canvas size).
pub(super) fn layout(
    snap: &GraphSnapshot,
    cols: Vec<Col>,
    show_midi: bool,
) -> (Vec<Placed>, Vec<EdgeGeo>, egui::Vec2) {
    // which columns need an external gutter, and on which side
    let mut need_l = vec![false; snap.nodes.len()];
    let mut need_r = vec![false; snap.nodes.len()];
    // v437: an external that owns a DEVICE column is drawn as a node, so its
    // wires are curves to that column — no stub gutter for it.
    let dev_nodes: std::collections::HashSet<usize> = cols
        .iter()
        .filter(|c| snap.nodes.get(c.node).is_some_and(|x| x.kind == NodeKind::External))
        .map(|c| c.node)
        .collect();
    for e in &snap.edges {
        if !edge_shown(e.kind, show_midi) {
            continue;
        }
        let ext = |n: usize| {
            snap.nodes.get(n).is_some_and(|x| x.kind == NodeKind::External) && !dev_nodes.contains(&n)
        };
        if ext(e.src.node) && !ext(e.dst.node) {
            need_l[e.dst.node] = true; // external output feeds our INPUT (left side)
        }
        if ext(e.dst.node) && !ext(e.src.node) {
            need_r[e.src.node] = true; // our OUTPUT feeds an external (right side)
        }
    }
    let mut placed: Vec<Placed> = Vec::new();
    let mut x = PAD;
    let mut max_h = 0.0f32;
    // group 0 = source devices, 1 = instances, 2 = sink devices (stable
    // within a group: the snapshot's order is kept).
    let group = |c: &Col| {
        if !dev_nodes.contains(&c.node) {
            1u8
        } else if dev_side(c) == DevSide::Left {
            0
        } else {
            2
        }
    };
    let mut cols = cols;
    cols.sort_by_key(|c| group(c));
    let mut last_group: Option<u8> = None;
    for c in cols {
        let is_dev = dev_nodes.contains(&c.node);
        let g = group(&c);
        if last_group.is_some_and(|l| l != g) {
            x += COL_GAP; // the group seam: twice the usual gap
        }
        last_group = Some(g);
        if need_l[c.node] {
            x += EXT_W;
        }
        let h = HEAD_H + c.rows.len().max(1) as f32 * ROW_H + PAD * 0.5;
        max_h = max_h.max(h);
        let rect = Rect::from_min_size(pos2(x, PAD), vec2(if is_dev { DEV_W } else { COL_W }, h));
        x = rect.max.x + if need_r[c.node] { EXT_W } else { 0.0 } + COL_GAP;
        placed.push(Placed { col: c, rect });
    }
    let by_node: BTreeMap<usize, usize> = placed
        .iter()
        .enumerate()
        .map(|(i, p)| (p.col.node, i))
        .collect();
    let mut geos = Vec::new();
    for (idx, e) in snap.edges.iter().enumerate() {
        if !edge_shown(e.kind, show_midi) {
            continue;
        }
        let midi = e.kind == EdgeKind::Midi;
        let src_col = by_node.get(&e.src.node).map(|&i| &placed[i]);
        let dst_col = by_node.get(&e.dst.node).map(|&i| &placed[i]);
        let geo = match (src_col, dst_col) {
            (Some(s), Some(d)) => {
                let (Some(p0), Some(p3)) = (anchor(s, &e.src.short), anchor(d, &e.dst.short))
                else {
                    continue;
                };
                let dx = ((p3.x - p0.x).abs() * 0.5).max(COL_GAP * 0.6);
                Geo::Curve([p0, p0 + vec2(dx, 0.0), p3 - vec2(dx, 0.0), p3])
            }
            (Some(s), None) => {
                let Some(a) = anchor(s, &e.src.short) else {
                    continue;
                };
                let n = &snap.nodes[e.dst.node];
                Geo::Stub {
                    a,
                    b: a + vec2(STUB_LEN, 0.0),
                    label: format!("{}:{}", n.client, e.dst.short),
                    label_left: false,
                }
            }
            (None, Some(d)) => {
                let Some(a) = anchor(d, &e.dst.short) else {
                    continue;
                };
                let n = &snap.nodes[e.src.node];
                Geo::Stub {
                    a,
                    b: a - vec2(STUB_LEN, 0.0),
                    label: format!("{}:{}", n.client, e.src.short),
                    label_left: true,
                }
            }
            (None, None) => continue,
        };
        geos.push(EdgeGeo { idx, midi, geo });
    }
    let w = x - COL_GAP + PAD;
    (placed, geos, vec2(w.max(1.0), max_h + PAD * 2.0))
}

/// Points of a cubic (for hit-testing and the dashed MIDI path).
fn bezier_points(p: &[Pos2; 4], n: usize) -> Vec<Pos2> {
    (0..=n)
        .map(|i| {
            let t = i as f32 / n as f32;
            let u = 1.0 - t;
            let w = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
            pos2(
                p[0].x * w[0] + p[1].x * w[1] + p[2].x * w[2] + p[3].x * w[3],
                p[0].y * w[0] + p[1].y * w[1] + p[2].y * w[2] + p[3].y * w[3],
            )
        })
        .collect()
}

fn seg_dist(p: Pos2, a: Pos2, b: Pos2) -> f32 {
    let ab = b - a;
    let l2 = ab.length_sq();
    let t = if l2 <= f32::EPSILON {
        0.0
    } else {
        ((p - a).dot(ab) / l2).clamp(0.0, 1.0)
    };
    (p - (a + ab * t)).length()
}

/// Distance from `p` to an edge's drawn path.
fn edge_distance(g: &Geo, p: Pos2) -> f32 {
    let pts = match g {
        Geo::Curve(c) => bezier_points(c, 24),
        Geo::Stub { a, b, .. } => vec![*a, *b],
    };
    pts.windows(2)
        .map(|w| seg_dist(p, w[0], w[1]))
        .fold(f32::MAX, f32::min)
}

/// The hover tooltip of one edge (ASCII arrow — arrows are tofu glyphs).
fn edge_tip(snap: &GraphSnapshot, idx: usize) -> String {
    let e = &snap.edges[idx];
    let nm = |n: usize| snap.nodes.get(n).map_or("?", |x| x.client.as_str());
    format!(
        "{}:{} -> {}:{}{}",
        nm(e.src.node),
        e.src.short,
        nm(e.dst.node),
        e.dst.short,
        if e.kind == EdgeKind::Midi { " (MIDI)" } else { "" }
    )
}

/// The sibling list of the WASAPI degraded view (doc § 10): live registry
/// entries other than this process.
fn degraded_peers(
    entries: Vec<crate::instances::InstanceEntry>,
    self_pid: u32,
) -> Vec<crate::instances::InstanceEntry> {
    entries.into_iter().filter(|e| e.pid != self_pid).collect()
}

/// v438 (ROUTE-ALL-W): what the Windows device list can and cannot show.
const DEVICES_COPY: &str = "Devices below are what Windows reports right now \u{2014} \
    playback and capture endpoints plus MIDI ports. Wires between them are not observable under \
    WASAPI, so none are drawn; the OS mixer decides what reaches which device.";

/// The pool-semantics legend (Law 6.4 — never "in3 = track 4").
const LEGEND: &str = "outputs carry the instance's master mix (L/R per slot) \u{b7} \
    inputs are the capture pool (armed tracks fan the ticked slots into takes) \u{b7} to send a \
    specific track to another instance, route it to master in the source instance";

/// WASAPI degraded copy (doc § 10, verbatim spirit).
const NO_GRAPH_COPY: &str = "WASAPI shared mode mixes at the OS level \u{2014} there \
    is no patch graph between instances. To route audio between slooper instances, create a \
    virtual-cable endpoint and patch it in the port list above; it appears as a regular device.";

// ── App seam + window ─────────────────────────────────────────────────────

impl App {
    /// The ONE open/close seam of the routing-graph window: the Settings
    /// button, the title-bar X and (future) palette entries all route here,
    /// so the watch command, the flag and the status echo cannot drift
    /// (Law 8.1: closed window = the manager performs zero graph reads).
    pub(super) fn set_igraph_open(&mut self, open: bool) {
        if self.igraph_open == open {
            return;
        }
        self.igraph_open = open;
        self.igraph_host = None;
        self.backend.cmd(Cmd::SetGraphWatch(open));
        self.igraph_peers_at = None;
        self.status = if open {
            "routing graph: window opened \u{2014} reading the server (\u{2264} 1 read/s while open)"
                .into()
        } else {
            "routing graph: window closed \u{2014} graph reads stopped".into()
        };
    }

    /// Which view the active backend can honestly offer right now.
    fn igraph_mode(&self) -> GraphMode {
        let env = std::env::var("SLOOPER_AUDIO_BACKEND").ok();
        let kind = crate::audio::resolve_backend(
            env.as_deref(),
            &self.win_backend,
            crate::audio::jack::dll::found().is_some(),
        );
        graph_mode(self.igraph_os_windows, kind)
    }
}

/// The routing-graph window (called from `ui_root` while open).
pub(super) fn window(ui: &mut egui::Ui, app: &mut App) {
    let mut open = app.igraph_open;
    let ctx = ui.ctx().clone();
    let id = egui::Id::new("igraph_window");
    let title = "Instance routing";
    let min = vec2(320.0, 200.0);
    if let Some(host) = app.igraph_host {
        let builder = host.builder(title).with_min_inner_size(min);
        ctx.show_viewport_immediate(egui::ViewportId::from_hash_of(id), builder, |ui, _| {
            open &= !ui.ctx().input(|i| i.viewport().close_requested());
            egui::CentralPanel::default().show(ui, |ui| body(ui, app));
        });
        if !open {
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            ctx.request_repaint();
        }
    } else if let Some(window) = egui::Window::new(kit::dialog_title(title))
        .id(id)
        .open(&mut open)
        .resizable(true)
        .default_pos([160.0, 120.0])
        .default_width(640.0)
        .default_height(360.0)
        .min_size(min)
        .show(&ctx, |ui| body(ui, app))
    {
        // Use egui's own title gesture, not a second hit box over the graph.
        // A resize or a scroll drag ending outside must stay in the root.
        let released = !ctx.embed_viewports()
            && ctx.drag_stopped_id() == Some(id.with("__title_click"))
            && ctx.input(|i| i.pointer.primary_released());
        if let Some(p) = ctx.pointer_interact_pos().filter(|p| released && !ctx.viewport_rect().contains(*p)) {
            let size = window.response.rect.size().max(min);
            let drop = p - vec2(size.x * 0.5, 0.0);
            app.igraph_host = Some(native_panel::Host::at_drop(&ctx, Some(drop), size));
            app.status = "routing graph: moved to a separate window".into();
            ctx.request_repaint();
        }
    }
    if !open {
        app.set_igraph_open(false);
    }
}

fn body(ui: &mut egui::Ui, app: &mut App) {
    let mode = app.igraph_mode();
    // ── top config row (law 3) ───────────────────────────────────────────
    ui.horizontal(|ui| {
        if mode == GraphMode::Live {
            if ui
                .button("Refresh")
                .on_hover_text("re-read the server graph now (reads are otherwise \u{2264} 1 per second)")
                .clicked()
            {
                app.backend.cmd(Cmd::GraphRead);
                app.status = "routing graph: re-reading the server".into();
            }
            let mut m = app.igraph_show_midi;
            if ui
                .checkbox(&mut m, "MIDI wires")
                .on_hover_text(
                    "show MIDI connections too \u{2014} every MIDI source is auto-connected, \
                     so they are off by default",
                )
                .changed()
            {
                app.igraph_show_midi = m;
                app.status = format!(
                    "routing graph: MIDI wires {}",
                    if m { "shown" } else { "hidden" }
                );
            }
            let mut a = app.igraph_show_all;
            if ui
                .checkbox(&mut a, "all slots")
                .on_hover_text("also list the unconnected slots of the fixed port pool")
                .changed()
            {
                app.igraph_show_all = a;
                app.status = format!(
                    "routing graph: {}",
                    if a { "all slots shown" } else { "connected slots only" }
                );
            }
            if let Some(s) = &app.igraph {
                let (txt, stale) = age_label(s.taken_at_ms, crate::instances::now_ms());
                let col = if stale { kit::active_palette().warn } else { kit::active_palette().caption };
                ui.label(egui::RichText::new(txt).small().color(col))
                    .on_hover_text("age of the snapshot drawn below");
            }
        }
    });
    ui.separator();
    match mode {
        // v1036: the WASAPI sibling/device lists are unbounded (one row per
        // device / instance) - the same shared scroll, vertical only (the
        // copy wraps), no bar while the lists fit.
        GraphMode::NoGraph => {
            let max_h = ui.available_height().max(80.0);
            let out = kit::floating_scroll(
                ui,
                |a| {
                    a.id_salt("igraph_degraded_scroll")
                        .max_height(max_h)
                        .hscroll(false)
                        .auto_shrink([false, true])
                },
                |ui| degraded(ui, app),
            );
            super::publish_scroll_extent(ui.ctx(), IGRAPH_DEGRADED_EXTENT, &out);
        }
        GraphMode::Live => live(ui, app),
    }
}

/// v1036: scroll-extent keys for the v1036 pins (content, viewport).
pub(super) const IGRAPH_SCROLL_EXTENT: &str = "igraph_scroll_extent";
pub(super) const IGRAPH_DEGRADED_EXTENT: &str = "igraph_degraded_extent";

/// WASAPI degraded view (doc § 10): sibling list + the honest explanation.
fn degraded(ui: &mut egui::Ui, app: &mut App) {
    let now = std::time::Instant::now();
    let stale = app
        .igraph_peers_at
        .is_none_or(|t| now.duration_since(t).as_millis() >= 1000);
    if stale {
        let dir = crate::instances::instances_dir();
        let live: Vec<_> = crate::instances::read_all(&dir)
            .into_iter()
            .filter(|e| crate::instances::pid_alive(e.pid, e.started_at_ms))
            .collect();
        app.igraph_peers = degraded_peers(live, std::process::id());
        app.igraph_peers_at = Some(now);
    }
    ui.label(egui::RichText::new(NO_GRAPH_COPY).small()); // v1037: explanatory paragraph - stays FULL tone (the weak tone is 2.70:1, law 8)
    ui.add_space(6.0);
    if let Some(snap) = &app.igraph {
        devices(ui, snap);
        ui.add_space(6.0);
    }
    if app.igraph_peers.is_empty() {
        empty_state(ui);
    } else {
        ui.label(
            egui::RichText::new(format!("{} other slooper instance(s):", app.igraph_peers.len()))
                .strong(),
        );
        for e in &app.igraph_peers {
            ui.label(format!(
                "{} \u{b7} pid {} \u{b7} v{}",
                e.name.as_deref().unwrap_or("slooper"),
                e.pid,
                e.version
            ));
        }
    }
}

/// v438: the Windows device list (four fixed groups, "none" when empty).
fn devices(ui: &mut egui::Ui, snap: &GraphSnapshot) {
    ui.label(egui::RichText::new(DEVICES_COPY).small()); // v1037: explanatory paragraph - stays FULL tone (the weak tone is 2.70:1, law 8)
    for g in crate::igraph::device_groups(snap) {
        ui.label(egui::RichText::new(format!("{} ({})", g.title, g.items.len())).strong());
        if g.items.is_empty() {
            ui.label(kit::dialog_note("none reported"));
        }
        for (name, detail) in &g.items {
            if detail.is_empty() {
                ui.label(name.as_str());
            } else {
                ui.label(format!("{name} \u{b7} {detail}"));
            }
        }
    }
}

fn empty_state(ui: &mut egui::Ui) {
    ui.label(egui::RichText::new("No other slooper instances detected on this server").strong());
    ui.label(kit::dialog_note(
        "start another slooper instance, or check that the audio server is running",
    ));
}

fn live(ui: &mut egui::Ui, app: &mut App) {
    let Some(snap) = app.igraph.clone() else {
        // The first read has not landed yet — say so, draw nothing.
        ui.label(egui::RichText::new("reading the audio server\u{2026}").weak());
        return;
    };
    let (show_midi, show_all) = (app.igraph_show_midi, app.igraph_show_all);
    let devs = device_columns(&snap, show_midi);
    if peer_count(&snap) == 0 {
        empty_state(ui);
        if devs.is_empty() {
            return;
        }
        ui.add_space(4.0);
    }
    let mut cols = columns(&snap, show_midi, show_all);
    cols.extend(devs);
    let (placed, geos, size) = layout(&snap, cols, show_midi);
    let legend_h = ui.text_style_height(&egui::TextStyle::Small) * 3.0;
    let avail = (ui.available_height() - legend_h).max(80.0);
    // v1036 (card t_433f7af3, law 6): the shared `kit::floating_scroll` (was a
    // themed raw ScrollArea::both) - bars only while the canvas overflows.
    let out = kit::floating_scroll(
        ui,
        |a| a.id_salt("igraph_scroll").max_height(avail).auto_shrink([false, true]),
        |ui| canvas(ui, &snap, &placed, &geos, size),
    );
    super::publish_scroll_extent(ui.ctx(), IGRAPH_SCROLL_EXTENT, &out);
    ui.add_space(4.0);
    ui.label(kit::dialog_note(LEGEND));
}

fn canvas(ui: &mut egui::Ui, snap: &GraphSnapshot, placed: &[Placed], geos: &[EdgeGeo], size: egui::Vec2) {
    let (resp, painter) = ui.allocate_painter(size, Sense::hover());
    let o = resp.rect.min.to_vec2();
    painter.rect_filled(resp.rect, 0.0, kit::KIT_BG);
    painter.rect_stroke(resp.rect, 0.0, Stroke::new(1.0, kit::active_palette().edge), StrokeKind::Inside);
    let small = egui::TextStyle::Small.resolve(ui.style());
    let body = egui::TextStyle::Body.resolve(ui.style());
    let mono = egui::TextStyle::Monospace.resolve(ui.style());

    // hovered edge (nearest within the pick radius)
    let hover = resp.hover_pos().map(|p| p - o).and_then(|p| {
        geos.iter()
            .map(|g| (g, edge_distance(&g.geo, p)))
            .filter(|(_, d)| *d <= ROW_H * 0.3)
            .min_by(|a, b| a.1.partial_cmp(&b.1).unwrap())
            .map(|(g, _)| g.idx)
    });

    // columns
    for p in placed {
        let n = &snap.nodes[p.col.node];
        let r = p.rect.translate(o);
        let is_self = n.kind == NodeKind::Self_;
        let is_dev = n.kind == NodeKind::External;
        let edge = if is_self { kit::active_palette().accent } else { kit::active_palette().muted };
        if is_dev {
            // device group = DASHED outline (instances are solid) — same kit tones
            let c = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
            for sh in Shape::dashed_line(&c, Stroke::new(1.0, edge), 6.0, 3.0) {
                painter.add(sh);
            }
        } else {
            painter.rect_stroke(r, 2.0, Stroke::new(1.0, edge), StrokeKind::Inside);
        }
        let clip = painter.with_clip_rect(r);
        let name_col = if is_self { kit::active_palette().accent } else { kit::active_palette().text };
        clip.text(
            r.min + vec2(8.0, 4.0),
            egui::Align2::LEFT_TOP,
            if is_dev { elide(&n.client, 26) } else { n.client.clone() },
            body.clone(),
            name_col,
        );
        let ident = if is_dev {
            let ins = p.col.rows.iter().filter(|r| !r.is_out).count();
            format!("device \u{b7} {ins} in \u{b7} {} out", p.col.rows.len() - ins)
        } else {
            format!(
            "{}pid {}{}",
            if is_self { "self \u{b7} " } else { "sibling \u{b7} " },
            n.pid.map_or("?".into(), |p| p.to_string()),
            n.version.as_deref().filter(|v| !v.is_empty()).map_or(String::new(), |v| format!(" \u{b7} v{v}")),
        )
        };
        clip.text(
            r.min + vec2(8.0, 4.0 + HEAD_H * 0.5),
            egui::Align2::LEFT_TOP,
            ident,
            small.clone(),
            kit::active_palette().caption,
        );
        painter.line_segment(
            [r.min + vec2(0.0, HEAD_H), r.min + vec2(r.width(), HEAD_H)],
            Stroke::new(1.0, kit::active_palette().sep),
        );
        if p.col.rows.is_empty() {
            clip.text(
                r.min + vec2(8.0, HEAD_H + ROW_H * 0.5),
                egui::Align2::LEFT_CENTER,
                "(no connected ports)",
                small.clone(),
                kit::active_palette().muted,
            );
        }
        for (i, row) in p.col.rows.iter().enumerate() {
            let y = r.min.y + HEAD_H + (i as f32 + 0.5) * ROW_H;
            let (x, al) = if row.is_out {
                (r.max.x - 8.0, egui::Align2::RIGHT_CENTER)
            } else {
                (r.min.x + 8.0, egui::Align2::LEFT_CENTER)
            };
            clip.text(pos2(x, y), al, if is_dev { elide(&row.short, 24) } else { row.short.clone() }, mono.clone(), if row.midi && is_dev { kit::active_palette().caption } else { kit::active_palette().text });
            let ax = if row.is_out { r.max.x } else { r.min.x };
            painter.circle_filled(pos2(ax, y), ROW_H * 0.2, if is_self { kit::active_palette().accent } else { kit::active_palette().muted });
        }
    }

    // edges
    for g in geos {
        let hot = hover == Some(g.idx);
        let col = if hot {
            kit::active_palette().accent
        } else if g.midi {
            kit::active_palette().muted
        } else {
            kit::active_palette().auto
        };
        let w = if hot { 2.5 } else { 1.5 };
        let stroke = Stroke::new(w, col);
        match &g.geo {
            Geo::Curve(c) => {
                let c = c.map(|q| q + o);
                if g.midi {
                    for s in Shape::dashed_line(&bezier_points(&c, 24), stroke, 5.0, 3.5) {
                        painter.add(s);
                    }
                } else {
                    painter.add(Shape::CubicBezier(
                        egui::epaint::CubicBezierShape::from_points_stroke(
                            c,
                            false,
                            egui::Color32::TRANSPARENT,
                            stroke,
                        ),
                    ));
                }
            }
            Geo::Stub {
                a,
                b,
                label,
                label_left,
            } => {
                let (a, b) = (*a + o, *b + o);
                painter.line_segment([a, b], Stroke::new(w, if hot { kit::active_palette().accent } else { kit::active_palette().muted }));
                let (al, dx) = if *label_left {
                    (egui::Align2::RIGHT_CENTER, -3.0)
                } else {
                    (egui::Align2::LEFT_CENTER, 3.0)
                };
                painter.text(
                    b + vec2(dx, 0.0),
                    al,
                    elide(label, 20),
                    small.clone(),
                    kit::active_palette().muted,
                );
            }
        }
    }
    if let Some(idx) = hover {
        resp.on_hover_text_at_pointer(edge_tip(snap, idx));
    } else if let Some(p) = resp.hover_pos().map(|p| p - o) {
        // v437: a device column's header names the FULL (elided) client
        if let Some(pl) = placed.iter().find(|pl| {
            snap.nodes[pl.col.node].kind == NodeKind::External
                && Rect::from_min_size(pl.rect.min, vec2(pl.rect.width(), HEAD_H)).contains(p)
        }) {
            resp.on_hover_text_at_pointer(snap.nodes[pl.col.node].client.clone());
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    //! v301 pure pins (the UI-driving pins live in ui.rs tests, same commit).
    use super::*;
    use crate::igraph::{GraphEdge, GraphNode, GraphPort};

    fn node(name: &str, kind: NodeKind, pid: u32) -> GraphNode {
        GraphNode {
            client: name.into(),
            pid: Some(pid),
            kind,
            version: Some("0.1.0".into()),
            backend: Some("jack".into()),
            ports: Vec::new(),
        }
    }
    fn edge(sn: usize, ss: &str, dn: usize, ds: &str, kind: EdgeKind) -> GraphEdge {
        GraphEdge {
            src: GraphPort { node: sn, short: ss.into() },
            dst: GraphPort { node: dn, short: ds.into() },
            kind,
        }
    }

    /// 0 self, 1 sibling, 2 external audio client, 3 external midi source.
    pub(crate) fn mock_snapshot() -> GraphSnapshot {
        GraphSnapshot {
            nodes: vec![
                node("slooper", NodeKind::Self_, 100),
                node("slooper-115", NodeKind::Sibling, 200),
                node("carla", NodeKind::External, 300),
                node("kbd", NodeKind::External, 400),
            ],
            edges: vec![
                edge(0, "out0", 1, "in0", EdgeKind::Audio),
                edge(1, "out1", 0, "in3", EdgeKind::Audio),
                edge(0, "out2", 2, "in_1", EdgeKind::Audio),
                edge(1, "midi_out", 0, "midi_in", EdgeKind::Midi),
                edge(3, "out", 1, "midi_in", EdgeKind::Midi),
            ],
            self_client: "slooper".into(),
            taken_at_ms: 1_000,
        }
    }

    /// `columns()` is slooper instances ONLY (an external never gets an
    /// instance column; externals appear as device columns via
    /// `device_columns`, or as stub labels when they own no column). Pinned
    /// by `v301_igraph_columns_model` + `v437_route_all_ui_device_columns_model`.
    /// Default = connected slots only, MIDI rows appear with the toggle.
    /// (v1063: the MODEL is unchanged — left/right is a `layout()` concern,
    /// pinned by `v1063_igraph_inputs_left_outputs_right_of_all_instances`.)
    #[test]
    fn v301_igraph_columns_model() {
        let snap = mock_snapshot();
        let cols = columns(&snap, false, false);
        assert_eq!(cols.len(), 2, "one column per slooper instance, none for externals");
        assert_eq!(cols[0].node, 0, "Self first");
        let names = |c: &Col| c.rows.iter().map(|r| r.short.clone()).collect::<Vec<_>>();
        assert_eq!(names(&cols[0]), ["in3", "out0", "out2"], "connected slots only, in<out order");
        assert_eq!(names(&cols[1]), ["in0", "out1"]);
        let with_midi = columns(&snap, true, false);
        assert_eq!(names(&with_midi[0]), ["in3", "out0", "out2", "midi_in"]);
        assert_eq!(names(&with_midi[1]), ["in0", "out1", "midi_in", "midi_out"]);
        let all = columns(&snap, false, true);
        assert_eq!(all[0].rows.len(), 2 * MAX_SLOTS, "all-slots reveals the fixed pool");
        assert!(
            all[0].rows.iter().position(|r| r.short == "in2").unwrap()
                < all[0].rows.iter().position(|r| r.short == "in10").unwrap(),
            "numeric, not lexical, order"
        );
        assert_eq!(peer_count(&snap), 1);
    }

    /// v820 (card t_b12f0fb0): an external that owns a device column is drawn
    /// as a node, so its wire is a CURVE, not a stub. Pins the rule the
    /// corrected `layout` doc names, against the real `layout()` output.
    #[test]
    fn v820_igraph_device_external_wire_is_curve_not_stub() {
        let mut snap = mock_snapshot();
        // Give the external `carla` (node 2) an audio input so it owns a device column.
        snap.nodes[2].ports = vec![crate::igraph::NodePort {
            short: "in_1".into(),
            is_output: false,
            kind: crate::igraph::PortKind::Audio,
            physical: true,
        }];
        let mut cols = columns(&snap, false, false);
        cols.extend(device_columns(&snap, false));
        let (_, geos, _) = layout(&snap, cols, false);
        let carla_wire = geos
            .iter()
            .find(|g| matches!(&g.geo, Geo::Curve(_)) && !g.midi)
            .map(|_| true);
        assert!(carla_wire.is_some(), "carla owns a device column: its wire must be a curve");
        assert!(
            !geos.iter().any(|g| matches!(&g.geo, Geo::Stub { label, .. } if label.starts_with("carla:"))),
            "no stub is drawn for an external that owns a device column"
        );
    }

    /// Edge geometry: curves anchor on the rows' outer edges at the row's
    /// centre. A wire to an external is a stub (own gutter + label) ONLY
    /// when that external owns no device column; an external with a device
    /// column is drawn as a node and its wires are curves (v437 rule, see
    /// `layout`'s `dev_nodes`).
    #[test]
    fn v301_igraph_layout_geometry_and_edges_anchor_on_rows() {
        let snap = mock_snapshot();
        let cols = columns(&snap, false, false);
        let (placed, geos, size) = layout(&snap, cols.clone(), false);
        assert_eq!(geos.len(), 3, "3 audio wires drawn (MIDI hidden)");
        assert!(size.x > 2.0 * COL_W && size.y > HEAD_H);
        let row_y = |p: &Placed, short: &str| {
            let i = p.col.rows.iter().position(|r| r.short == short).unwrap();
            p.rect.min.y + HEAD_H + (i as f32 + 0.5) * ROW_H
        };
        match &geos[0].geo {
            Geo::Curve(c) => {
                assert_eq!(c[0], pos2(placed[0].rect.max.x, row_y(&placed[0], "out0")));
                assert_eq!(c[3], pos2(placed[1].rect.min.x, row_y(&placed[1], "in0")));
            }
            g => panic!("expected curve, got {g:?}"),
        }
        match &geos[2].geo {
            Geo::Stub { a, b, label, label_left } => {
                assert_eq!(a.x, placed[0].rect.max.x);
                assert!(b.x > a.x && !label_left);
                assert_eq!(label, "carla:in_1");
            }
            g => panic!("expected stub, got {g:?}"),
        }
        assert!(
            placed[1].rect.min.x - placed[0].rect.max.x >= COL_GAP + EXT_W,
            "the external gutter is reserved beside the column that owns the stub"
        );
        // MIDI toggle adds the MIDI wires (curve + inbound external stub)
        let (_, with_midi, _) = layout(&snap, columns(&snap, true, false), true);
        assert_eq!(with_midi.len(), 5);
        assert_eq!(with_midi.iter().filter(|g| g.midi).count(), 2);
        // Inbound external: label LEFT of its stub.
        let inb = with_midi.iter().find(|g| matches!(&g.geo, Geo::Stub { label_left: true, .. }));
        assert!(inb.is_some(), "external -> our input draws a left stub");
    }

    /// v437 (card t_01ef5755): device columns — audio always, MIDI behind the
    /// toggle, "other" ports only when wired, empty clients get no column.
    #[test]
    fn v437_route_all_ui_device_columns_model() {
        use crate::igraph::{NodePort, PortKind};
        let np = |s: &str, out: bool, kind| NodePort { short: s.into(), is_output: out, kind, physical: true };
        let mut snap = mock_snapshot();
        snap.nodes[3].ports = vec![np("kbd_out", true, PortKind::Midi)]; // kbd: MIDI only
        snap.nodes[2].ports = vec![np("in_1", false, PortKind::Audio), np("cv", false, PortKind::Other)];
        let d = device_columns(&snap, false);
        assert_eq!(d.iter().map(|c| c.node).collect::<Vec<_>>(), [2], "kbd has only MIDI: hidden with the toggle off");
        assert_eq!(d[0].rows.iter().map(|r| r.short.as_str()).collect::<Vec<_>>(), ["in_1"], "'other' port skipped when unwired");
        let d = device_columns(&snap, true);
        assert_eq!(d.iter().map(|c| c.node).collect::<Vec<_>>(), [2, 3]);
        assert!(d[1].rows[0].midi && d[1].rows[0].is_out);
    }

    /// v437 acceptance (re-targeted by v1063, law 9.3a): 60+ ports on a device
    /// never overlap its neighbours or the canvas bounds — columns are
    /// disjoint, rows stay inside their box, and the canvas grows (scrolls)
    /// to hold everything. A 64-port SOURCE sits LEFT of the instances, a
    /// 64-port mixed interface RIGHT, each one seam apart.
    #[test]
    fn v437_route_all_ui_no_overlap_at_60_plus_ports() {
        use crate::igraph::{NodePort, PortKind};
        let mut snap = mock_snapshot();
        let mixed: Vec<NodePort> = (0..64)
            .map(|i| NodePort { short: format!("playback_{i}"), is_output: i % 2 == 1, kind: PortKind::Audio, physical: true })
            .collect();
        let source: Vec<NodePort> = (0..64)
            .map(|i| NodePort { short: format!("capture_{i}"), is_output: true, kind: PortKind::Audio, physical: true })
            .collect();
        snap.nodes[2].ports = mixed;
        snap.nodes[3].ports = source;
        let mut cols = columns(&snap, true, true);
        cols.extend(device_columns(&snap, true));
        assert!(cols.iter().any(|c| c.rows.len() >= 64), "a 64-port device column exists");
        let (placed, _geos, size) = layout(&snap, cols, true);
        for (i, a) in placed.iter().enumerate() {
            assert!(a.rect.min.x >= 0.0 && a.rect.min.y >= 0.0, "inside the canvas origin");
            assert!(a.rect.max.x <= size.x && a.rect.max.y <= size.y, "canvas holds column {i}: {:?} vs {size:?}", a.rect);
            let need = HEAD_H + a.col.rows.len() as f32 * ROW_H;
            assert!(a.rect.height() >= need, "rows fit inside their own box");
            for b in &placed[i + 1..] {
                assert!(!a.rect.intersects(b.rect), "columns {:?} / {:?} overlap", a.rect, b.rect);
            }
        }
        let (dev, inst): (Vec<_>, Vec<_>) = placed.iter().partition(|p| snap.nodes[p.col.node].kind == NodeKind::External);
        let first_inst = inst.iter().map(|p| p.rect.min.x).fold(f32::MAX, f32::min);
        let last_inst = inst.iter().map(|p| p.rect.max.x).fold(0.0, f32::max);
        assert_eq!(dev.len(), 2);
        for d in &dev {
            match dev_side(&d.col) {
                DevSide::Left => assert!(d.rect.max.x + COL_GAP <= first_inst, "source device sits left of the instances, one seam apart"),
                DevSide::Right => assert!(d.rect.min.x >= last_inst + COL_GAP, "sink/mixed device sits right of the instances, one seam apart"),
            }
        }
        assert_eq!(dev.iter().filter(|d| dev_side(&d.col) == DevSide::Left).count(), 1);
    }

    /// v1063 (card t_908518ec, doc § 9 law 9.3a): signal reads left→right.
    /// With >= 2 sibling instances, every INPUT port anchor sits on the left
    /// edge of its node body and every OUTPUT port anchor on the right edge;
    /// a source device (outputs only) is left of ALL instances, a sink
    /// device (inputs only) right of ALL of them, so a wire from a source
    /// into an instance and from an instance into a sink both run rightwards.
    #[test]
    fn v1063_igraph_inputs_left_outputs_right_of_all_instances() {
        use crate::igraph::{NodePort, PortKind};
        let np = |s: &str, out: bool| NodePort { short: s.into(), is_output: out, kind: PortKind::Audio, physical: true };
        let mut snap = mock_snapshot();
        snap.nodes.push(node("slooper-300", NodeKind::Sibling, 300)); // 4: second sibling
        snap.nodes.push(node("alsa_input.usb", NodeKind::External, 0)); // 5: source device
        snap.nodes.push(node("alsa_output.sink", NodeKind::External, 0)); // 6: sink device
        snap.nodes[5].ports = vec![np("capture_FL", true), np("capture_FR", true)];
        snap.nodes[6].ports = vec![np("playback_FL", false), np("playback_FR", false)];
        snap.edges.push(edge(5, "capture_FL", 0, "in0", EdgeKind::Audio));
        snap.edges.push(edge(4, "out0", 6, "playback_FL", EdgeKind::Audio));
        snap.edges.push(edge(0, "out1", 4, "in1", EdgeKind::Audio));
        let mut cols = columns(&snap, false, false);
        cols.extend(device_columns(&snap, false));
        let (placed, geos, _) = layout(&snap, cols, false);
        let of = |node: usize| placed.iter().find(|p| p.col.node == node).unwrap();
        let inst: Vec<&Placed> = placed.iter().filter(|p| snap.nodes[p.col.node].kind != NodeKind::External).collect();
        assert!(inst.len() >= 3, "self + two siblings");
        let first_inst = inst.iter().map(|p| p.rect.min.x).fold(f32::MAX, f32::min);
        let last_inst = inst.iter().map(|p| p.rect.max.x).fold(0.0, f32::max);
        // every port anchor: inputs on the left edge, outputs on the right edge, text rows inside
        for p in &placed {
            for r in &p.col.rows {
                let a = anchor(p, &r.short).unwrap();
                if r.is_out {
                    assert_eq!(a.x, p.rect.max.x, "output {} anchors on the RIGHT edge", r.short);
                } else {
                    assert_eq!(a.x, p.rect.min.x, "input {} anchors on the LEFT edge", r.short);
                }
                assert_eq!(a.x < p.rect.center().x, !r.is_out, "inputs left of the body centre, outputs right");
            }
        }
        // device groups bracket the instances
        let src = of(5);
        let snk = of(6);
        assert!(src.rect.max.x < first_inst, "source device is left of ALL instances");
        assert!(snk.rect.min.x > last_inst, "sink device is right of ALL instances");
        // the two device-wires run rightwards: start x < end x
        for (idx, what) in [(5usize, "source -> instance"), (6, "instance -> sink")] {
            let g = geos.iter().find(|g| g.idx == idx).unwrap();
            let Geo::Curve(c) = &g.geo else { panic!("{what}: curve") };
            assert!(c[0].x < c[3].x, "{what} flows left to right");
        }
    }

    /// v1069 (card t_c09e8520, doc § 9 law 9.3a): the ORDER contract the
    /// `placed[]` indices in `v301_igraph_layout_geometry_and_edges_anchor_on_rows`
    /// lean on, stated explicitly — a future layout change that reorders
    /// columns fails HERE instead of passing silently. `layout()` places
    /// [source devices | instances (Self first, then snapshot order) | sink
    /// devices], each group stable in snapshot order, and the placed order
    /// matches the painted left→right x order. The v1063 pin covers
    /// anchors/side-of-instances; nothing covered the full column order.
    #[test]
    fn v1069_igraph_column_order_contract() {
        use crate::igraph::{NodePort, PortKind};
        let np = |s: &str, out: bool, kind| NodePort { short: s.into(), is_output: out, kind, physical: true };
        let mut snap = mock_snapshot();
        // carla (2): audio INPUTS only -> sink side; kbd (3): MIDI OUT -> source side.
        snap.nodes[2].ports = vec![np("in_1", false, PortKind::Audio)];
        snap.nodes[3].ports = vec![np("out", true, PortKind::Midi)];
        snap.edges.push(edge(2, "in_1", 1, "in1", EdgeKind::Audio)); // carla wired -> owns a device column
        let mut cols = columns(&snap, true, false);
        cols.extend(device_columns(&snap, true));
        let (placed, _, _) = layout(&snap, cols, false);
        // 9.3a order: source device (3), instances Self-then-snapshot (0, 1), sink (2).
        let order = placed.iter().map(|p| p.col.node).collect::<Vec<_>>();
        assert_eq!(order, [3, 0, 1, 2], "law 9.3a column order: source devices, Self first, snapshot order, sink devices");
        // the placed order IS the painted order: left-to-right non-decreasing x.
        for w in placed.windows(2) {
            assert!(w[0].rect.min.x <= w[1].rect.min.x, "placed[] order matches the left→right paint order");
        }
        // instance-only model (what the v301 geometry pin lays out): instances
        // keep Self-first + snapshot order, never interleaved with devices.
        let (placed, _, _) = layout(&snap, columns(&snap, false, false), false);
        assert_eq!(placed.iter().map(|p| p.col.node).collect::<Vec<_>>(), [0, 1], "instance-only order: Self first, then snapshot order");
        // stability: a new sibling appended to the snapshot lands AFTER the
        // existing instances (group order is stable, not reordered).
        snap.nodes.push(node("slooper-300", NodeKind::Sibling, 300));
        snap.edges.push(edge(1, "out1", 4, "in0", EdgeKind::Audio));
        let mut cols = columns(&snap, false, false);
        cols.extend(device_columns(&snap, false));
        let (placed, _, _) = layout(&snap, cols, false);
        let inst = placed.iter().filter(|p| snap.nodes[p.col.node].kind != NodeKind::External).map(|p| p.col.node).collect::<Vec<_>>();
        assert_eq!(inst, [0, 1, 4], "snapshot order is stable within the instance group");
    }

    /// Hover: the nearest edge within the pick radius wins; the tooltip
    /// names the FULL ports (ASCII arrow — arrows are tofu glyphs).
    #[test]
    fn v301_igraph_edge_hover_pick_and_tip() {
        let snap = mock_snapshot();
        let (_, geos, _) = layout(&snap, columns(&snap, false, false), false);
        let Geo::Curve(c) = &geos[0].geo else { panic!() };
        let mid = bezier_points(c, 2)[1];
        assert!(edge_distance(&geos[0].geo, mid) < 0.01, "midpoint lies on the wire");
        assert!(edge_distance(&geos[0].geo, mid + vec2(0.0, 80.0)) > ROW_H * 0.3);
        assert_eq!(edge_tip(&snap, 0), "slooper:out0 -> slooper-115:in0");
        assert_eq!(edge_tip(&snap, 3), "slooper-115:midi_out -> slooper:midi_in (MIDI)");
        assert!(edge_tip(&snap, 0).is_ascii());
    }

    /// Honest states: the stale marker, the WASAPI-only degraded gate, and
    /// the sibling list that never lists self (doc § 9.5 / § 10).
    #[test]
    fn v301_igraph_honest_state_rules() {
        let (t, stale) = age_label(1_000, 1_800);
        assert!(!stale && t.contains("0.8 s"), "{t}");
        let (t, stale) = age_label(1_000, 1_000 + STALE_AFTER_MS);
        assert!(stale && t.starts_with("STALE"), "{t}");
        // gated on the ACTIVE BACKEND, never the OS alone (doc § 10).
        assert_eq!(graph_mode(true, BackendKind::Wasapi), GraphMode::NoGraph);
        assert_eq!(graph_mode(true, BackendKind::Jack), GraphMode::Live, "native JACK on Windows");
        assert_eq!(graph_mode(false, BackendKind::Wasapi), GraphMode::Live, "Linux never degrades");
        assert_eq!(graph_mode(false, BackendKind::Jack), GraphMode::Live);
        let ent = |pid| crate::instances::InstanceEntry {
            pid,
            name: None,
            backend: "wasapi".into(),
            version: "0.1".into(),
            started_at_ms: 1,
        };
        let peers = degraded_peers(vec![ent(5), ent(6)], 5);
        assert_eq!(peers.len(), 1);
        assert_eq!(peers[0].pid, 6, "self is never its own sibling");
        assert_eq!(elide("short", 20), "short");
        assert_eq!(elide("a-very-long-external-client-name:in_1", 10).chars().count(), 10);
        assert!(elide("a-very-long-external-client-name", 10).ends_with('\u{2026}'));
    }

    /// Law 8 (doctrine): every tone the window paints with is an EXISTING
    /// kit token and clears 3:1 against BOTH the canvas and the panel.
    /// (No new tones are introduced — measured ratios in the assert text.)
    #[test]
    fn v301_igraph_tones_clear_the_3_to_1_floor() {
        let lin = |c: u8| {
            let c = c as f32 / 255.0;
            if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
        };
        let lum = |c: egui::Color32| 0.2126 * lin(c.r()) + 0.7152 * lin(c.g()) + 0.0722 * lin(c.b());
        let ratio = |a: egui::Color32, b: egui::Color32| {
            let (x, y) = (lum(a), lum(b));
            (x.max(y) + 0.05) / (x.min(y) + 0.05)
        };
        let panel = egui::Context::default().global_style().visuals.panel_fill;
        for (name, c) in [
            ("ACCENT", kit::ACCENT),
            ("AUTO", kit::AUTO),
            ("MUTED", kit::MUTED),
            ("CAPTION", kit::CAPTION),
            ("TEXT", kit::TEXT),
            ("WARN", kit::WARN),
        ] {
            let (rc, rp) = (ratio(c, kit::KIT_BG), ratio(c, panel));
            assert!(rc >= 3.0, "{name} vs canvas {rc:.2}:1 < 3:1");
            assert!(rp >= 3.0, "{name} vs panel {rp:.2}:1 < 3:1");
        }
    }

    /// Completeness audit (v54/v72 echo-inventory lineage): every
    /// interactive affordance of the window writes `app.status`, every
    /// control carries hover text, the open/close seam arms/disarms the
    /// manager (Law 8.1), the title-bar X routes through the seam, and no
    /// new colour literal / track-slot label sneaks in.
    #[test]
    fn v301_igraph_completeness_audit() {
        let src = include_str!("igraph_view.rs");
        let prod = &src[..src.find("#[cfg(test)]").unwrap()];
        let code: String = prod
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        // every .clicked()/.changed() block echoes
        let mut n = 0;
        for key in [".clicked()", ".changed()"] {
            let mut from = 0;
            while let Some(i) = code[from..].find(key) {
                let at = from + i + key.len();
                from = at;
                let blk_end = (at + 700).min(code.len());
                let blk = &code[at..blk_end];
                let end = blk.find("\n            }\n").map_or(blk.len(), |e| e + 1);
                assert!(
                    blk[..end].contains("app.status ="),
                    "affordance at {key} has no status echo: {}",
                    &blk[..end.min(120)]
                );
                n += 1;
            }
        }
        assert!(n >= 3, "scan broke: only {n} affordances found (Refresh + 2 toggles)");
        assert_eq!(code.matches(".on_hover_text(").count(), 4, "3 controls + the snapshot-age label carry hover text");
        // Law 8.1 seam: both directions of the watch command, one place
        let on = concat!("self.backend.cmd(Cmd::", "SetGraphWatch(open));");
        assert_eq!(code.matches(on).count(), 1, "the ONE seam arms/disarms the manager");
        let x = concat!("if !open {\n        app.", "set_igraph_open(false);");
        assert!(code.contains(x), "the window X routes through the seam");
        assert!(code.contains(concat!("Cmd::", "GraphRead")), "Refresh asks for a read");
        // no forked chrome: zero colour literals in this file
        assert!(!code.contains(concat!("Color32::", "from_")), "kit tokens only (doctrine laws 6/7)");
        // Law 6.4: never label a slot as a track
        assert!(!code.to_lowercase().contains("in3 = track"), "slots are never labelled as tracks");
        assert!(LEGEND.contains("capture pool") && LEGEND.contains("route it to master"));
        // glyph law: every painted non-ASCII char is proven-covered
        for ch in LEGEND.chars().chain(NO_GRAPH_COPY.chars()).chain(DEVICES_COPY.chars()) {
            assert!(ch.is_ascii() || ['\u{b7}', '\u{2014}', '\u{2026}'].contains(&ch), "tofu risk {ch:?}");
        }
    }
}
