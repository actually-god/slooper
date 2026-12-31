//! T4 (THEME-7, card t_943c0c14): the custom-element layer — OVERLAYS +
//! SKINS, the engine behind docs/THEMING-DESIGN.md § 11 (§ 11.10 is the
//! delta list this module implements).
//!
//! A theme gains two ADDITIVE top-level blocks:
//! - `overlay` — a bounded list of elements; each is a set of drawing
//!   primitives (rect / line / circle / arc / bezier / polyline / text /
//!   image) anchored to named base-GUI surfaces, with parameters allowed to
//!   be `"=expr"` bindings over the READ-ONLY once-per-frame [`OverlayVm`]
//!   (§ 11.3) evaluated by the EXISTING pure expression language. Elements
//!   may iterate the VM's edge list (`"for": "edges"`) so dynamic patch
//!   cables are data (§ 11.7 row 1).
//! - `skins` — paint recipes for the existing control family (fader / knob /
//!   toggle / led) consulted at the law-6 shared renderers' paint seams
//!   (§ 11.4). Paint-only: the base widget keeps hit-test, ranges, hover
//!   text, keyboard and value computation.
//!
//! SAFETY (D6 / § 11.5): a theme is data — no code executes, no fs/net/env/
//! audio/project access beyond the theme's OWN asset folder (capped PNGs,
//! flat-fill fallback). Every failure is a [`Diag`] through the EXISTING
//! resolver path (D5 rows 16–22) echoed by `theme::echo` — never a panic,
//! never a Settings list (v323 retired it). The whole paint pass runs under
//! `catch_unwind` (row 22) and NEVER calls `request_repaint` (v251/v269
//! paint-tier laws untouched — the `v331_overlay_no_repaint_wake` source
//! pin owns that).
//!
//! Back-compat (§ 11.6): `"slooper-theme": 1` files without these keys load
//! byte-identically — absent blocks resolve to `None` and the zero-cost
//! path (no view-model snapshot, no pass) is what the built-in look and
//! every existing theme keeps.

use std::collections::HashMap;
use std::sync::RwLock;

use egui::{Color32, Context, CornerRadius, Id, LayerId, Order, Pos2, Rect, Shape, Stroke, Vec2};

use super::{expr, jsonc, schema, Diag};

// ---------------------------------------------------------------------------
// Budgets — WORK limits, deterministic (design § 11.5). Each const gets ONE
// GEOM_BASE roster row in src/ui/design_audit.rs with its justification
// (law 9 / D3 pattern).
// ---------------------------------------------------------------------------

/// Overlay elements per theme (§ 11.5).
pub const MAX_ELEMENTS: usize = 256;
/// Drawing primitives per element (§ 11.5).
pub const MAX_PRIMS_PER_ELEMENT: usize = 64;
/// Expression nodes per element binding (§ 11.5; the evaluator's own depth
/// cap ≤ 16 still applies inside each binding).
pub const MAX_BIND_NODES: usize = 256;
/// Total primitives in the overlay block (§ 11.5).
pub const MAX_PRIMS_TOTAL: usize = 1024;
/// View-model edge cap (§ 11.3). [`build_edges`] FLAGS truncation, but the
/// only production caller (`App::overlay_vm_at`) discards the flag, so a
/// truncated frame loses its later cables without an echo.
pub const MAX_EDGES: usize = 512;
/// v711: [`VmParam::kind`] codes — the two row shapes `fxgui::param_row` paints.
pub const PARAM_KIND_SLIDER: u8 = 0;
pub const PARAM_KIND_PICKER: u8 = 1;
/// v358 (ANALOG-2): cables drawn at full density. Above it `$dense` is
/// true and the bundled analog theme falls back to hot-only cables. 32 =
/// the legibility limit (a 64-track rack with every track keyed from two
/// others is 128 cables — a hairball, not a patch bay) and sits ~2 orders
/// below the frame budget (the v358 pin measures the full-density frame).
pub const CABLE_DENSE_CAP: usize = 32;
/// One image asset's size cap (§ 11.5).
pub const MAX_IMAGE_BYTES: u64 = 512 * 1024;
/// One image's pixel-dimension cap (§ 11.5).
pub const MAX_IMAGE_PX: u32 = 2048;
/// All image assets of one theme, combined cap (§ 11.5) — counted in
/// DECODED RGBA bytes (w*h*4 per image, v1019), never the compressed file
/// length: a flat 2048x2048 PNG compresses ~1000:1, so file-byte accounting
/// admitted ~768 MiB of RGBA under this cap.
pub const MAX_THEME_IMAGE_BYTES: u64 = 4 * 1024 * 1024;
/// v392 (ANALOG-S3): the cap on `skins.<kind>.paint` primitives per skin
/// kind — the skin's own budget (a skin paints once per control, so the
/// worst frame is `MAX_LOOPS` strips x 6 controls x this cap, though only
/// on-screen controls evaluate; the v392 budget pin measures that against
/// [`FRAME_BUDGET_MS`]).
pub const SKIN_PRIM_CAP: usize = 12;
/// Per-frame cost budget (§ 11.5): 2 ms at the track ceiling (`MAX_LOOPS`
/// = 128; the v331/v338 pins run the full ceiling, the v358 cable pins run
/// 64 tracks — also measured at 128 on 2026-12-15: 0.77 ms full-density /
/// 1.69 ms dense-128). The spike measured ~75× headroom at 64 tracks, § 11.9.
pub const FRAME_BUDGET_MS: f32 = 2.0;
/// Bezier/arc tessellation steps per curve — the FLOOR of the polyline
/// paint form (the spike's 24-step cable measured +0.027 ms/frame at 64
/// tracks — 8 keeps the sampled curve sub-pixel at fader-scale geometry).
/// v383: a bezier no longer uses this flat count — see `cubic_steps`
/// (length/curvature-adaptive: a cable across 20+ tracks showed facets at
/// a fixed 8). Arcs keep it.
pub const CURVE_SUBDIV: usize = 8;
/// v383: the adaptive bezier's CEILING (steps per curve). The worst
/// REAL cable — 20+ rows across a tall strip stack, ~2900 px — wants ~150
/// at the flatness tolerance below; 160 holds it, and caps a hostile
/// control polygon so the v358 frame-budget pin holds at any geometry.
pub const CURVE_SUBDIV_MAX: usize = 160;
/// v383: the chord-deviation tolerance (px) the adaptive tessellation
/// holds a bezier to — sub-pixel at 1x, so no facet is visible.
pub const CURVE_FLAT_TOL_PX: f32 = 0.1;
/// The VM's edge dst sentinel for master-bound routes (§ 11.3 kind Master).
pub const EDGE_MASTER: u16 = u16::MAX;

// ---------------------------------------------------------------------------
// Anchor surfaces — the registry's name space (§ 11.2). The registry EXTENDS
// the `MixGeom` record-at-paint precedent (single home, law 7); anchors
// resolve AT PAINT TIME from the frame's recorded rects, so decoration
// follows the base layout in every `layout.scale_interactables` mode.
// ---------------------------------------------------------------------------

/// The v1 anchor surfaces. `param.row` resolves to the first recorded row
/// whose [`VmParam::track`] matches the element's track.
pub const ANCHOR_SURFACES: &[&str] = &[
    "mixer.column",
    "mixer.head",
    "mixer.fader",
    "mixer.gain",
    "mixer.pan",
    "mixer.strip",
    // v358 (ANALOG-2): the patch-cable jack plates — per-track rects the
    // mixer RECORDS at paint time (dock-strip rail / column-gap socket).
    // Theme geometry never computes them; cables follow the live rects.
    "mixer.strip_jack",
    "mixer.column_jack",
    "master.meter",
    "master.fader",
    "param.row",
];

/// Anchor point inside the resolved surface rect (§ 11.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Point {
    Center,
    Top,
    Bottom,
    Left,
    Right,
}

impl Point {
    fn at(self, r: Rect) -> Pos2 {
        match self {
            Point::Center => r.center(),
            Point::Top => Pos2::new(r.center().x, r.min.y),
            Point::Bottom => Pos2::new(r.center().x, r.max.y),
            Point::Left => Pos2::new(r.min.x, r.center().y),
            Point::Right => Pos2::new(r.max.x, r.center().y),
        }
    }
}

/// An anchor's track index: a literal, or a binding (the `for: "edges"`
/// iteration answers `$src`/`$dst` — a cable's two ends ride the CURRENT
/// edge, § 11.7 row 1).
#[derive(Clone, Debug)]
pub enum AnchorTrack {
    Lit(u16),
    Ex(expr::Ex),
}

/// One anchor: `{ surface, track?, point?, offset? }` (§ 11.2).
#[derive(Clone, Debug)]
pub struct Anchor {
    pub surface: &'static str,
    pub track: Option<AnchorTrack>,
    pub point: Point,
    /// Fixed xy offset added to the resolved point (§ 11.2).
    pub offset: (f32, f32),
    /// v383: `"scale_to": [w, h]` — the base size (pt) this anchor's
    /// offset and every `$a[i].k`-scaled dimension were AUTHORED for. The
    /// live factor is `min(rect.w / w, rect.h / h)` over the NON-ZERO axes
    /// (a 0 axis is ignored: `[0, 30]` = height only), 1.0 at the base
    /// size, clamped to `ANCHOR_K_RANGE`: a jack plate that grows with its
    /// track grows the cable's plug, sag and halo with it. None = k 1.0.
    pub scale_to: Option<(f32, f32)>,
}

/// v383: the clamp of an anchor's `k` factor (a hostile / degenerate rect
/// can never blow a plug up past 4x or collapse it below a quarter).
pub const ANCHOR_K_RANGE: (f32, f32) = (0.25, 4.0);
/// v383: the cap `$a[i].kc` applies to `k` — the CROSS-size factor (plug
/// radii, halo ring, plate thickness): a 2x-tall plate grows the loop's
/// reach fully but never turns a 4.5 pt plug into a 9 pt cartoon. A
/// precomputed binding (not `min($a[i].k, 1.5)` in the theme): the frame
/// budget pin priced the extra expression nodes at +37 % on the Windows
/// runner's dense-128 frame.
pub const ANCHOR_KC_CAP: f32 = 1.5;

// ---------------------------------------------------------------------------
// Primitives — the CLOSED set (§ 11.10 item 1). Every geometric parameter
// is an `expr::Ex` (a literal parses to Ex::Num/Color at resolve time, so
// paint is uniform); text content is the ONE plain string (the expression
// language NEVER sees text — § 11.3 label rule).
// ---------------------------------------------------------------------------

/// Image fit modes (§ 11.10 item 1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    /// Scale to the rect, keep the image aspect (letterbox inside).
    Fit,
    /// Tile the image across the rect (bounded draw count).
    Tile,
    /// Stretch to the rect exactly.
    Stretch,
}

/// A resolved drawing primitive.
#[derive(Clone, Debug)]
pub enum Prim {
    Rect {
        x: expr::Ex,
        y: expr::Ex,
        w: expr::Ex,
        h: expr::Ex,
        radius: f32,
        fill: expr::Ex,
        stroke_w: f32,
        stroke: Option<expr::Ex>,
    },
    Line {
        x0: expr::Ex,
        y0: expr::Ex,
        x1: expr::Ex,
        y1: expr::Ex,
        width: f32,
        color: expr::Ex,
    },
    Circle {
        cx: expr::Ex,
        cy: expr::Ex,
        r: expr::Ex,
        fill: Option<expr::Ex>,
        stroke_w: f32,
        stroke: Option<expr::Ex>,
    },
    Arc {
        cx: expr::Ex,
        cy: expr::Ex,
        r: expr::Ex,
        /// Start/end angle, DEGREES, clockwise from +x.
        a0: f32,
        a1: f32,
        width: f32,
        color: expr::Ex,
    },
    /// Cubic bezier — control points are expressions over the anchor
    /// geometry + optional static offsets (§ 11.10 item 1). Painted as the
    /// tessellated polyline form ([`CURVE_SUBDIV`] steps per curve).
    Bezier {
        x0: expr::Ex,
        y0: expr::Ex,
        cx0: expr::Ex,
        cy0: expr::Ex,
        cx1: expr::Ex,
        cy1: expr::Ex,
        x1: expr::Ex,
        y1: expr::Ex,
        /// v358 (ANALOG-2): a BINDING (was a literal) — cable thickness
        /// follows the edge's hot/kind state (`sel($hot, 4.0, 2.0)`).
        width: expr::Ex,
        color: expr::Ex,
    },
    /// Polyline — the tessellated paint form as first-class data.
    Polyline {
        pts: Vec<(expr::Ex, expr::Ex)>,
        width: f32,
        color: expr::Ex,
        closed: bool,
    },
    /// Text — literal content, or `source: "anchor"`: the engine copies the
    /// base widget's OWN painted label at paint time (a paint-time copy;
    /// names NEVER enter the view-model, § 11.3 label rule).
    Text {
        x: expr::Ex,
        y: expr::Ex,
        source: TextSource,
        text: String,
        size: f32,
        color: expr::Ex,
        /// v383: `"align"` — where (x, y) sits on the galley (default
        /// top-left, the v331 behavior).
        align: TextAlign,
        /// v383: optional backing plate color — a padded rounded rect
        /// painted behind the galley (the law-8 surface the text is read
        /// against; the theme picks a plate that clears 3:1 with the text).
        plate: Option<expr::Ex>,
        /// v383: optional 1 px plate outline (the cable kind's color).
        plate_stroke: Option<expr::Ex>,
    },
    /// Image — a theme-folder PNG (§ 11.5 asset rules).
    Image {
        x: expr::Ex,
        y: expr::Ex,
        w: expr::Ex,
        h: expr::Ex,
        src: String,
        fit: Fit,
    },
}

/// v383: where a text primitive's (x, y) sits on its galley/plate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextAlign {
    /// (x, y) = the top-left corner (the v331 default).
    TopLeft,
    /// (x, y) = the center.
    Center,
    /// (x, y) = the left edge, vertically centered (a tag hung off a
    /// point — the cable label's form).
    MidLeft,
}

/// Where a text primitive's content comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TextSource {
    /// The literal `text` string.
    Literal,
    /// Copy the anchor surface's own painted label (track surfaces only in
    /// v1; other surfaces drop the element this frame — row-18 shape).
    Anchor,
    /// v383: the cable's own label, composed at paint time from the
    /// iteration's `(src, dst, kind)` + the paint-time slot-name copies
    /// (`OverlayFrame::edge_slots`) — `SC T3 -> T5`, `T2 -> T4`,
    /// `SC <effect> T3 -> T5`. Names NEVER enter the VM (§ 11.3 label
    /// rule); only valid inside a `for: \"cables\"` / `\"edges\"` element
    /// (anywhere else the prim drops, the row-18 shape).
    Edge,
}

/// Z-layer (§ 11.2). L0 (skins) is the `skins` block, not an element layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    /// Painted after the surface's content, clipped to the anchor surface
    /// rect (rides the surface's own layer — see the § 11.2 amendment).
    Surface,
    /// The Foreground canvas (patch cables), clipped to the anchor union
    /// or the mixer viewport, excluding live protected base paint.
    Canvas,
}

/// Element iteration (§ 11.10 item 2; the engine-card refinement recorded
/// as a § 11.10 amendment — dynamic edge counts need a loop the schema
/// sketch did not spell out).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Per {
    /// Draw the element once (default).
    Once,
    /// Draw the element once per VM edge; the iteration answers `$src`,
    /// `$dst`, `$kind` to every binding of the element.
    Edges,
    /// v358 (ANALOG-2): draw the element once per CABLE — every VM edge
    /// EXCEPT the master-bound ones (the normalled default: every track
    /// reaches the master unless routed away, so a cable per track would
    /// be pure noise). Same `$src`/`$dst`/`$kind` bindings as `Edges`,
    /// plus the cable family: `$hot`, `$show`, `$dense`, `$is_sc` /
    /// `$is_slot` / `$is_route` (derived from the SAME snapshot).
    Cables,
    /// v338 (ANALOG-1): draw the element once per VM track; the iteration
    /// answers `$track` (the index — anchor track bindings ride it) and
    /// `$track.<field>` (any VmTrack field, the same table `$vm.track[i]`
    /// reads) to every binding of the element.
    Tracks,
}

/// One resolved overlay element.
#[derive(Clone, Debug)]
pub struct Element {
    pub id: String,
    pub layer: Layer,
    pub per: Per,
    /// Optional visibility expression (bool); falsy → the element (this
    /// iteration) is skipped silently.
    pub when: Option<expr::Ex>,
    pub anchors: Vec<Anchor>,
    pub prims: Vec<Prim>,
    /// v358 (ANALOG-2): `"clip": "mixer.view"` — clip the element to the
    /// mixer's VIEWPORT (the rect the strips / columns paint inside)
    /// instead of the anchor union: a cable's slack loop bulges OUTSIDE
    /// the two jack rects it joins, and an endpoint scrolled out of view
    /// must still run to the viewport edge. The rect is recorded each
    /// frame; absent → the element drops (row 18).
    pub clip: Option<ClipTo>,
}

/// v358: the closed set of element clip surfaces (one entry in v1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipTo {
    MixerView,
}

/// The resolved `overlay` block. `None` on `Resolved` = the block was
/// absent OR rejected whole (row 16: "overlay BLOCK rejected; tokens+skins
/// survive") — either way the zero-cost path.
#[derive(Clone, Debug)]
pub struct OverlayDoc {
    pub elements: Vec<Element>,
    /// True when ANY binding references `$vm.*` — the once-per-frame
    /// snapshot is built only then (zero cost otherwise, card AC2).
    pub needs_vm: bool,
}

impl OverlayDoc {
    /// v387 (card t_b470fb82): does this theme draw jack plates at all
    /// (any element anchored on `mixer.strip_jack` / `mixer.column_jack`)?
    /// The App-side cable-drag gesture exists exactly while this holds —
    /// built-in and every theme without plates stay gesture-free.
    pub fn draws_jacks(&self) -> bool {
        self.elements.iter().any(|e| {
            e.anchors
                .iter()
                .any(|a| a.surface == "mixer.strip_jack" || a.surface == "mixer.column_jack")
        })
    }
}

// ---------------------------------------------------------------------------
// Skins (§ 11.4) — kind-level paint recipes for the law-6 shared renderers.
// ---------------------------------------------------------------------------

/// The v1 skin families (§ 11.4): one seam per control kind.
pub const SKIN_KINDS: &[&str] = &["fader", "knob", "toggle", "led", "spectrum", "meter"];

/// v397 (ANALOG-S7): the two MASTER OUT data-surface skin kinds. They take
/// ONLY `paint[]` (housing / graticule, evaluated once per frame at the
/// `master_out_body` seam, AFTER the base painter, against `$rect.*`) plus
/// the engine toggles below — never a chrome/indicator/replace (a chrome
/// would cover the bars; a replace has no base widget to hide).
pub const DATA_SKIN_KINDS: &[&str] = &["spectrum", "meter"];

/// v397: the engine toggles a data skin may request. `mask: "ladder"` =
/// a 1 px bed-coloured scan row every `SPEC_BAR_PITCH_PX` over the LIT
/// part of each bar (POINTS spectrum + master meter); `trace: "phosphor"`
/// = a second, wide dim stroke under the LINE spectrum curve. Both are
/// PAINT ONLY — no bar rect, mapping or hit-test moves. Default = both off
/// (a theme without them paints the pre-S7 pixels byte-for-byte).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DataFx {
    pub ladder: bool,
    pub phosphor: bool,
}

/// What rides the value: a fader CAP at the value position, or a knob
/// POINTER at `angle(value)` — both computed by the engine from the SAME
/// normalized value the base widget uses, clamped 0..1 (§ 11.4). The color
/// is the theme's resolved accent (kit single source, law 7); a custom
/// indicator color is an additive future key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Indicator {
    Cap,
    Pointer,
}

/// The chrome zone replacement: a vector recipe or a theme-folder image.
#[derive(Clone, Debug)]
pub enum Chrome {
    Vector {
        fill: expr::Ex,
        stroke: Option<expr::Ex>,
        width: f32,
        radius: f32,
    },
    Image {
        src: String,
        fit: Fit,
    },
}

/// One kind's skin.
#[derive(Clone, Debug)]
pub struct Skin {
    pub chrome: Option<Chrome>,
    pub indicator: Option<Indicator>,
    /// v392 (ANALOG-S3): the skin's primitive list — the SAME closed grammar
    /// as overlay elements, evaluated against the seam vars + `$rect.*`,
    /// painted after the chrome and before the indicator. Capped at
    /// [`SKIN_PRIM_CAP`].
    pub paint: Vec<Prim>,
    /// v392 (ANALOG-S3): `"replace": true` — the seam wraps the base widget
    /// in a scoped transparent-`Visuals` override (`App::skin_scope`), so
    /// the base rail/handle/fill are not painted at all (Sense, hit-test,
    /// ranges, hover text untouched). False = the v331 cover-up, unchanged.
    pub replace: bool,
    /// v397 (ANALOG-S7): `"mask": "ladder"` on `skins.spectrum` / `skins.meter`.
    pub mask_ladder: bool,
    /// v397 (ANALOG-S7): `"trace": "phosphor"` on `skins.spectrum`.
    pub trace_phosphor: bool,
}

/// The resolved `skins` block.
#[derive(Clone, Debug, Default)]
pub struct SkinsDoc {
    pub fader: Option<Skin>,
    pub knob: Option<Skin>,
    pub toggle: Option<Skin>,
    pub led: Option<Skin>,
    /// v397 (ANALOG-S7): the MASTER OUT spectrum / meter housing skins.
    pub spectrum: Option<Skin>,
    pub meter: Option<Skin>,
    /// True when ANY skin binding references `$vm.*`.
    pub needs_vm: bool,
}

impl SkinsDoc {
    pub fn get(&self, kind: &str) -> Option<&Skin> {
        match kind {
            "fader" => self.fader.as_ref(),
            "knob" => self.knob.as_ref(),
            "toggle" => self.toggle.as_ref(),
            "led" => self.led.as_ref(),
            "spectrum" => self.spectrum.as_ref(),
            "meter" => self.meter.as_ref(),
            _ => None,
        }
    }
    pub fn is_empty(&self) -> bool {
        self.fader.is_none()
            && self.knob.is_none()
            && self.toggle.is_none()
            && self.led.is_none()
            && self.spectrum.is_none()
            && self.meter.is_none()
    }
    /// v392: does the skin for `kind` replace (suppress) the base paint?
    pub fn replaces(&self, kind: &str) -> bool {
        self.get(kind).is_some_and(|s| s.replace)
    }
}

// ---------------------------------------------------------------------------
// Resolve-time validation (called from `theme::resolve_inner`, AFTER the
// contrast-floor loop so the row-21 check sees the FINAL surface fills).
// ---------------------------------------------------------------------------

/// Outcome of validating the `overlay` / `skins` blocks: the resolved docs
/// + diagnostics (D5 rows 16–22 texts are EXACT — the doc is the contract).
pub struct ResolvedOverlay {
    pub overlay: Option<OverlayDoc>,
    pub skins: Option<SkinsDoc>,
    pub diags: Vec<Diag>,
}

/// Validate + resolve one theme file's `overlay` / `skins` blocks. PURE:
/// reads the jsonc tree only; every failure is a [`Diag`]; budgets are
/// checked before any element work is stored.
///
/// `floor_surfaces` = the theme's FINAL resolved panel/window fills (the
/// surfaces row-21 text primitives are checked against, law 8).
pub fn resolve_blocks(file: &str, root: &[jsonc::Member], floor_surfaces: &[Color32]) -> ResolvedOverlay {
    let mut diags: Vec<Diag> = Vec::new();
    let overlay = root
        .iter()
        .find(|m| m.key == "overlay")
        .and_then(|m| resolve_overlay_block(file, m, floor_surfaces, &mut diags));
    let skins = root
        .iter()
        .find(|m| m.key == "skins")
        .and_then(|m| resolve_skins_block(file, m, floor_surfaces, &mut diags));
    ResolvedOverlay { overlay, skins, diags }
}

/// Row 16: a budget violation rejects the WHOLE overlay block (the theme
/// survives — tokens+skins do). `None` = absent/ignored/rejected; the diag
/// (when any) is pushed by the failing path.
fn resolve_overlay_block(
    file: &str,
    m: &jsonc::Member,
    floors: &[Color32],
    diags: &mut Vec<Diag>,
) -> Option<OverlayDoc> {
    let jsonc::Val::Obj(members) = &m.node.val else {
        diags.push(Diag::new(
            file,
            m.node.pos,
            format!("overlay must be an object, got {} — ignored", m.node.kind()),
        ));
        return None;
    };
    let Some(elements_node) = members.iter().find(|e| e.key == "elements") else {
        diags.push(Diag::new(file, m.node.pos, "overlay needs an \"elements\" array — ignored"));
        return None;
    };
    let jsonc::Val::Arr(elements) = &elements_node.node.val else {
        diags.push(Diag::new(
            file,
            elements_node.node.pos,
            format!(
                "overlay.elements must be an array, got {} — ignored",
                elements_node.node.kind()
            ),
        ));
        return None;
    };
    if elements.len() > MAX_ELEMENTS {
        diags.push(Diag::new(
            file,
            elements_node.node.pos,
            format!(
                "overlay budget exceeded: {} > {MAX_ELEMENTS} elements",
                elements.len()
            ),
        ));
        return None;
    }
    // Total-primitive budget — counted BEFORE any element work (a hostile
    // file must not buy 256×64 primitives of parse work).
    let mut total_prims = 0usize;
    for el in elements {
        if let Some(p) = el.get("primitives") {
            if let jsonc::Val::Arr(a) = &p.val {
                total_prims += a.len();
            }
        }
    }
    if total_prims > MAX_PRIMS_TOTAL {
        diags.push(Diag::new(
            file,
            elements_node.node.pos,
            format!(
                "overlay budget exceeded: {total_prims} > {MAX_PRIMS_TOTAL} primitives"
            ),
        ));
        return None;
    }

    let mut els: Vec<Element> = Vec::with_capacity(elements.len());
    let mut needs_vm = false;
    for el in elements {
        match resolve_element(file, el, floors, diags) {
            Ok(Some(e)) => {
                needs_vm |= element_needs_vm(&e);
                els.push(e);
            }
            Ok(None) => {}
            // Row 16 (per-element / per-binding budget): the BLOCK dies.
            Err(()) => return None,
        }
    }
    Some(OverlayDoc {
        elements: els,
        needs_vm,
    })
}

/// Does any binding of this element reference `$vm.*`? (The snapshot is
/// built only when something reads it.)
fn element_needs_vm(e: &Element) -> bool {
    // v358: an iteration element (edges / cables / tracks) walks the VM's
    // own tables — it needs the snapshot even when no binding names `$vm`.
    if e.per != Per::Once {
        return true;
    }
    if let Some(w) = &e.when {
        if ex_needs_vm(w) {
            return true;
        }
    }
    for a in &e.anchors {
        if let Some(AnchorTrack::Ex(ex)) = &a.track {
            if ex_needs_vm(ex) {
                return true;
            }
        }
    }
    e.prims.iter().any(prim_needs_vm)
}

fn ex_needs_vm(ex: &expr::Ex) -> bool {
    match ex {
        // v338: the `for: "tracks"` iteration vars (`$track`, `$track.*`)
        // read the VM's track table — they gate the snapshot build exactly
        // like the `$vm.*` paths do.
        expr::Ex::Var(n) => n.starts_with("vm.") || n == "track" || n.starts_with("track."),
        expr::Ex::Call(_, args) => args.iter().any(ex_needs_vm),
        expr::Ex::Bin(_, a, b) => ex_needs_vm(a) || ex_needs_vm(b),
        expr::Ex::Neg(a) => ex_needs_vm(a),
        expr::Ex::Num(_) | expr::Ex::Color(_) => false,
    }
}

fn prim_needs_vm(p: &Prim) -> bool {
    match p {
        Prim::Rect { x, y, w, h, fill, stroke, .. } => {
            [x, y, w, h, fill].iter().any(|e| ex_needs_vm(e))
                || stroke.as_ref().is_some_and(ex_needs_vm)
        }
        Prim::Line { x0, y0, x1, y1, color, .. } => {
            [x0, y0, x1, y1, color].iter().any(|e| ex_needs_vm(e))
        }
        Prim::Circle { cx, cy, r, fill, stroke, .. } => {
            [cx, cy, r].iter().any(|e| ex_needs_vm(e))
                || fill.as_ref().is_some_and(ex_needs_vm)
                || stroke.as_ref().is_some_and(ex_needs_vm)
        }
        Prim::Arc { cx, cy, r, color, .. } => [cx, cy, r, color].iter().any(|e| ex_needs_vm(e)),
        Prim::Bezier { x0, y0, cx0, cy0, cx1, cy1, x1, y1, width, color } => {
            [x0, y0, cx0, cy0, cx1, cy1, x1, y1, width, color].iter().any(|e| ex_needs_vm(e))
        }
        Prim::Polyline { pts, color, .. } => {
            pts.iter().any(|(a, b)| ex_needs_vm(a) || ex_needs_vm(b)) || ex_needs_vm(color)
        }
        Prim::Text { x, y, color, plate, plate_stroke, .. } => {
            [x, y, color].iter().any(|e| ex_needs_vm(e))
                || plate.as_ref().is_some_and(ex_needs_vm)
                || plate_stroke.as_ref().is_some_and(ex_needs_vm)
        }
        Prim::Image { x, y, w, h, .. } => [x, y, w, h].iter().any(|e| ex_needs_vm(e)),
    }
}

fn resolve_element(
    file: &str,
    el: &jsonc::Node,
    floors: &[Color32],
    diags: &mut Vec<Diag>,
) -> Result<Option<Element>, ()> {
    let jsonc::Val::Obj(members) = &el.val else {
        elem_diag(file, el.pos, diags, "#", &format!("element must be an object, got {} — dropped", el.kind()));
        return Ok(None);
    };
    let get = |k: &str| members.iter().find(|m| m.key == k).map(|m| &m.node);
    let id = get("id")
        .and_then(|n| match &n.val {
            jsonc::Val::Str(s) => Some(s.clone()),
            _ => None,
        })
        .unwrap_or_else(|| format!("#{}", el.pos.line));
    // layer
    let layer = match get("layer") {
        Some(n) => match &n.val {
            jsonc::Val::Str(s) if s == "surface" => Layer::Surface,
            jsonc::Val::Str(s) if s == "canvas" => Layer::Canvas,
            _ => {
                elem_diag(file, n.pos, diags, &id, "layer must be \"surface\" or \"canvas\"");
                return Ok(None);
            }
        },
        None => {
            elem_diag(file, el.pos, diags, &id, "element needs a \"layer\"");
            return Ok(None);
        }
    };
    // for: "edges" | "tracks" (absent = once)
    let per = match get("for") {
        None => Per::Once,
        Some(n) => match &n.val {
            jsonc::Val::Str(s) if s == "edges" => Per::Edges,
            // v358 (ANALOG-2): the cable view of the routing table.
            jsonc::Val::Str(s) if s == "cables" => Per::Cables,
            // v338 (ANALOG-1): the per-track iteration (tapes, cheeks,
            // tick scales — the design's per-track decoration family).
            jsonc::Val::Str(s) if s == "tracks" => Per::Tracks,
            _ => {
                elem_diag(
                    file,
                    n.pos,
                    diags,
                    &id,
                    "\"for\" must be \"edges\", \"cables\" or \"tracks\"",
                );
                return Ok(None);
            }
        },
    };
    // when (optional visibility expression)
    let when = match get("when") {
        None => None,
        Some(n) => match parse_binding(file, n, &id, "when", diags)? {
            Some(ex) => Some(ex),
            None => return Ok(None),
        },
    };
    // anchors (1..=2 in v1)
    let Some(anchors_node) = get("anchors") else {
        elem_diag(file, el.pos, diags, &id, "element needs an \"anchors\" array");
        return Ok(None);
    };
    let jsonc::Val::Arr(anchor_list) = &anchors_node.val else {
        elem_diag(file, anchors_node.pos, diags, &id, "anchors must be an array");
        return Ok(None);
    };
    if anchor_list.is_empty() || anchor_list.len() > 2 {
        elem_diag(file, anchors_node.pos, diags, &id, "anchors must hold 1 or 2 entries in v1");
        return Ok(None);
    }
    let mut anchors: Vec<Anchor> = Vec::new();
    for a in anchor_list {
        match resolve_anchor(file, a, &id, diags) {
            Ok(Some(a)) => anchors.push(a),
            Ok(None) => return Ok(None),
            Err(()) => return Err(()),
        }
    }
    // primitives
    let Some(prims_node) = get("primitives") else {
        elem_diag(file, el.pos, diags, &id, "element needs a \"primitives\" array");
        return Ok(None);
    };
    let jsonc::Val::Arr(prims) = &prims_node.val else {
        elem_diag(file, prims_node.pos, diags, &id, "primitives must be an array");
        return Ok(None);
    };
    if prims.len() > MAX_PRIMS_PER_ELEMENT {
        // Row 16: a per-element budget violation rejects the BLOCK.
        diags.push(Diag::new(
            file,
            prims_node.pos,
            format!(
                "overlay budget exceeded: {} > {MAX_PRIMS_PER_ELEMENT} primitives in element \"{id}\"",
                prims.len()
            ),
        ));
        return Err(());
    }
    let mut ps: Vec<Prim> = Vec::with_capacity(prims.len());
    for p in prims {
        match resolve_prim(file, p, &id, floors, diags) {
            Ok(Some(p)) => ps.push(p),
            Ok(None) => return Ok(None),
            Err(()) => return Err(()),
        }
    }
    // clip (optional; v358) — a closed name set, anything else drops the
    // element with a stated diag (never a silent no-clip).
    let clip = match get("clip") {
        None => None,
        Some(n) => match &n.val {
            jsonc::Val::Str(s) if s == "mixer.view" => Some(ClipTo::MixerView),
            _ => {
                elem_diag(file, n.pos, diags, &id, "clip must be \"mixer.view\"");
                return Ok(None);
            }
        },
    };
    Ok(Some(Element { id, layer, per, when, anchors, prims: ps, clip }))
}

fn resolve_anchor(file: &str, a: &jsonc::Node, id: &str, diags: &mut Vec<Diag>) -> Result<Option<Anchor>, ()> {
    let jsonc::Val::Obj(members) = &a.val else {
        anchor_diag(file, a.pos, id, diags, "anchor must be an object");
        return Ok(None);
    };
    let get = |k: &str| members.iter().find(|m| m.key == k).map(|m| &m.node);
    let Some(surface) = get("surface") else {
        anchor_diag(file, a.pos, id, diags, "anchor needs a \"surface\"");
        return Ok(None);
    };
    let jsonc::Val::Str(name) = &surface.val else {
        anchor_diag(file, surface.pos, id, diags, "anchor surface must be a string");
        return Ok(None);
    };
    // Row 19 FIRST: a protected surface is refused by NAME even when the
    // registry does not know it (the design's example is exactly this).
    // The row's diag text carries NO element wrapper (the table is exact).
    if let Some(sur) = schema::surface(name) {
        if sur.protect {
            diags.push(Diag::new(
                file,
                surface.pos,
                format!("overlay anchored to protected surface \"{name}\""),
            ));
            return Ok(None);
        }
    }
    // Row 17: unknown anchor surface → element dropped.
    let surface: &'static str = match ANCHOR_SURFACES.iter().find(|s| **s == name.as_str()) {
        Some(s) => s,
        None => {
            anchor_diag(file, surface.pos, id, diags, &format!("unknown anchor \"{name}\""));
            return Ok(None);
        }
    };
    // track (optional; literal or binding)
    let track = match get("track") {
        None => None,
        Some(n) => match &n.val {
            jsonc::Val::Num(v) if v.is_finite() && (0.0..=u16::MAX as f64).contains(v) => {
                Some(AnchorTrack::Lit(*v as u16))
            }
            jsonc::Val::Str(s) if s.starts_with('=') || expr::parse_hex(s).is_some() => {
                match parse_binding(file, n, id, "track", diags)? {
                    Some(ex) => Some(AnchorTrack::Ex(ex)),
                    None => return Ok(None),
                }
            }
            _ => {
                anchor_diag(file, n.pos, id, diags, "anchor track must be a number, hex or \"=expr\"");
                return Ok(None);
            }
        },
    };
    // point (default center)
    let point = match get("point") {
        None => Point::Center,
        Some(n) => match &n.val {
            jsonc::Val::Str(s) if s == "center" => Point::Center,
            jsonc::Val::Str(s) if s == "top" => Point::Top,
            jsonc::Val::Str(s) if s == "bottom" => Point::Bottom,
            jsonc::Val::Str(s) if s == "left" => Point::Left,
            jsonc::Val::Str(s) if s == "right" => Point::Right,
            _ => {
                anchor_diag(file, n.pos, id, diags, "anchor point must be center|top|bottom|left|right");
                return Ok(None);
            }
        },
    };
    // offset (optional [x, y])
    let mut offset = (0.0f32, 0.0f32);
    if let Some(o) = get("offset") {
        let jsonc::Val::Arr(pair) = &o.val else {
            anchor_diag(file, o.pos, id, diags, "anchor offset must be [x, y]");
            return Ok(None);
        };
        if pair.len() != 2 {
            anchor_diag(file, o.pos, id, diags, "anchor offset must be [x, y]");
            return Ok(None);
        }
        offset = match (&pair[0].val, &pair[1].val) {
            (jsonc::Val::Num(x), jsonc::Val::Num(y)) if x.is_finite() && y.is_finite() => {
                (*x as f32, *y as f32)
            }
            _ => {
                anchor_diag(file, o.pos, id, diags, "anchor offset must be numbers");
                return Ok(None);
            }
        };
    }
    // v383: scale_to (optional [w, h], both finite > 0)
    let mut scale_to = None;
    if let Some(o) = get("scale_to") {
        let ok = match &o.val {
            jsonc::Val::Arr(pair) if pair.len() == 2 => match (&pair[0].val, &pair[1].val) {
                (jsonc::Val::Num(w), jsonc::Val::Num(h))
                    if w.is_finite() && h.is_finite() && *w >= 0.0 && *h >= 0.0 && (*w > 0.0 || *h > 0.0) =>
                {
                    Some((*w as f32, *h as f32))
                }
                _ => None,
            },
            _ => None,
        };
        match ok {
            Some(v) => scale_to = Some(v),
            None => {
                anchor_diag(file, o.pos, id, diags, "anchor scale_to must be [w, h] (>= 0, not both 0)");
                return Ok(None);
            }
        }
    }
    Ok(Some(Anchor { surface, track, point, offset, scale_to }))
}

/// Resolve one binding node into an `expr::Ex`. `Ok(None)` = rejected with
/// a diag pushed (element drops); `Err(())` = row-16 budget (block dies).
/// Literals parse to Ex::Num / Ex::Color.
fn parse_binding(
    file: &str,
    n: &jsonc::Node,
    id: &str,
    what: &str,
    diags: &mut Vec<Diag>,
) -> Result<Option<expr::Ex>, ()> {
    match &n.val {
        jsonc::Val::Num(v) if v.is_finite() => Ok(Some(expr::Ex::Num(*v))),
        jsonc::Val::Num(_) => {
            bind_diag(file, n.pos, id, what, diags, "number is not finite");
            Ok(None)
        }
        jsonc::Val::Str(s) => {
            if let Some(hex) = expr::parse_hex(s) {
                return Ok(Some(expr::Ex::Color(hex)));
            }
            let Some(rest) = s.strip_prefix('=') else {
                bind_diag(
                    file,
                    n.pos,
                    id,
                    what,
                    diags,
                    &format!("\"{s}\" is not a number, color or \"=expr\" binding"),
                );
                return Ok(None);
            };
            let mut budget = MAX_BIND_NODES;
            match expr::parse(rest, &mut budget) {
                Ok(ex) => Ok(Some(ex)),
                Err(e) => {
                    let msg = match e {
                        expr::ExprErr::Msg(m) => m,
                        expr::ExprErr::Budget => {
                            format!(
                                "overlay budget exceeded: binding over {MAX_BIND_NODES} expression nodes"
                            )
                        }
                    };
                    // A BUDGET violation is row 16 (block-level); a plain
                    // parse error drops the element (row-17 shape).
                    if msg.contains("budget exceeded") {
                        diags.push(Diag::new(file, n.pos, msg));
                        return Err(());
                    }
                    bind_diag(file, n.pos, id, what, diags, &msg);
                    Ok(None)
                }
            }
        }
        _ => {
            bind_diag(file, n.pos, id, what, diags, "expects a number, color or \"=expr\" binding");
            Ok(None)
        }
    }
}

fn resolve_prim(
    file: &str,
    p: &jsonc::Node,
    id: &str,
    floors: &[Color32],
    diags: &mut Vec<Diag>,
) -> Result<Option<Prim>, ()> {
    let jsonc::Val::Obj(members) = &p.val else {
        prim_diag(file, p.pos, id, diags, "primitive must be an object");
        return Ok(None);
    };
    let get = |k: &str| members.iter().find(|m| m.key == k).map(|m| &m.node);
    let Some(kind) = get("kind") else {
        prim_diag(file, p.pos, id, diags, "primitive needs a \"kind\"");
        return Ok(None);
    };
    let jsonc::Val::Str(kind) = &kind.val else {
        prim_diag(file, kind.pos, id, diags, "primitive kind must be a string");
        return Ok(None);
    };
    // Required param: absent → default; malformed → element drops. These
    // are MACROS (not closures) so the diag list is touched at the call
    // site only — closures capturing `&mut diags` collide with the direct
    // prim_diag calls in the match arms below.
    macro_rules! req {
        ($k:expr, $def:expr) => {
            match get($k) {
                None => Ok($def),
                Some(n) => match parse_binding(file, n, id, $k, diags)? {
                    Some(ex) => Ok(ex),
                    // A malformed binding drops the ELEMENT (the diag is
                    // already emitted); only a BUDGET violation propagates
                    // Err and kills the block (row 16).
                    None => return Ok(None),
                },
            }
        };
    }
    macro_rules! req_num {
        ($k:expr, $def:expr) => { req!($k, expr::Ex::Num($def)) };
    }
    macro_rules! req_col {
        ($k:expr, $def:expr) => { req!($k, expr::Ex::Color($def)) };
    }
    macro_rules! opt_col {
        ($k:expr) => {
            match get($k) {
                None => Ok(None),
                Some(n) => match parse_binding(file, n, id, $k, diags)? {
                    Some(ex) => Ok(Some(ex)),
                    None => return Ok(None),
                },
            }
        };
    }
    macro_rules! opt_num {
        ($k:expr, $def:expr) => {
            match get($k) {
                None => Ok($def),
                Some(n) => match parse_binding(file, n, id, $k, diags)? {
                    Some(expr::Ex::Num(v)) if v.is_finite() => Ok(v as f32),
                    Some(_) => {
                        prim_diag(file, n.pos, id, diags, &format!("\"{}\" needs a number", $k));
                        return Ok(None);
                    }
                    None => return Ok(None),
                },
            }
        };
    }
    match kind.as_str() {
        "rect" => Ok(Some(Prim::Rect {
            x: req_num!("x", 0.0)?,
            y: req_num!("y", 0.0)?,
            w: req_num!("w", 0.0)?,
            h: req_num!("h", 0.0)?,
            radius: opt_num!("radius", 0.0)?,
            fill: req_col!("fill", [200, 200, 200, 255])?,
            stroke_w: opt_num!("stroke_width", 0.0)?,
            stroke: opt_col!("stroke")?,
        })),
        "line" => Ok(Some(Prim::Line {
            x0: req_num!("x0", 0.0)?,
            y0: req_num!("y0", 0.0)?,
            x1: req_num!("x1", 0.0)?,
            y1: req_num!("y1", 0.0)?,
            width: opt_num!("width", 1.0)?,
            color: req_col!("color", [255, 255, 255, 255])?,
        })),
        "circle" => Ok(Some(Prim::Circle {
            cx: req_num!("cx", 0.0)?,
            cy: req_num!("cy", 0.0)?,
            r: req_num!("r", 0.0)?,
            fill: opt_col!("fill")?,
            stroke_w: opt_num!("stroke_width", 0.0)?,
            stroke: opt_col!("stroke")?,
        })),
        "arc" => Ok(Some(Prim::Arc {
            cx: req_num!("cx", 0.0)?,
            cy: req_num!("cy", 0.0)?,
            r: req_num!("r", 0.0)?,
            a0: opt_num!("a0", 0.0)?,
            a1: opt_num!("a1", 360.0)?,
            width: opt_num!("width", 1.0)?,
            color: req_col!("color", [255, 255, 255, 255])?,
        })),
        "bezier" => Ok(Some(Prim::Bezier {
            x0: req_num!("x0", 0.0)?,
            y0: req_num!("y0", 0.0)?,
            cx0: req_num!("cx0", 0.0)?,
            cy0: req_num!("cy0", 0.0)?,
            cx1: req_num!("cx1", 0.0)?,
            cy1: req_num!("cy1", 0.0)?,
            x1: req_num!("x1", 0.0)?,
            y1: req_num!("y1", 0.0)?,
            width: req_num!("width", 2.0)?,
            color: req_col!("color", [255, 255, 255, 255])?,
        })),
        "polyline" => {
            let Some(pts_node) = get("points") else {
                prim_diag(file, p.pos, id, diags, "polyline needs \"points\"");
                return Ok(None);
            };
            let jsonc::Val::Arr(list) = &pts_node.val else {
                prim_diag(file, pts_node.pos, id, diags, "polyline points must be an array");
                return Ok(None);
            };
            if list.len() < 2 || list.len() > MAX_PRIMS_PER_ELEMENT {
                prim_diag(
                    file,
                    pts_node.pos,
                    id,
                    diags,
                    &format!("polyline needs 2..={MAX_PRIMS_PER_ELEMENT} [x, y] points"),
                );
                return Ok(None);
            }
            let mut pts = Vec::with_capacity(list.len());
            for pt in list {
                let jsonc::Val::Arr(pair) = &pt.val else {
                    prim_diag(file, pt.pos, id, diags, "polyline point must be [x, y]");
                    return Ok(None);
                };
                if pair.len() != 2 {
                    prim_diag(file, pt.pos, id, diags, "polyline point must be [x, y]");
                    return Ok(None);
                }
                let x = parse_binding(file, &pair[0], id, "polyline point x", diags)?;
                let y = parse_binding(file, &pair[1], id, "polyline point y", diags)?;
                match (x, y) {
                    (Some(x), Some(y)) => pts.push((x, y)),
                    _ => return Ok(None),
                }
            }
            Ok(Some(Prim::Polyline {
                pts,
                width: opt_num!("width", 1.5)?,
                color: req_col!("color", [255, 255, 255, 255])?,
                closed: matches!(get("closed"), Some(n) if matches!(n.val, jsonc::Val::Bool(true))),
            }))
        }
        "text" => {
            let source = match get("source") {
                None => TextSource::Literal,
                Some(n) => match &n.val {
                    jsonc::Val::Str(s) if s == "anchor" => TextSource::Anchor,
                    jsonc::Val::Str(s) if s == "edge" => TextSource::Edge,
                    _ => {
                        prim_diag(file, n.pos, id, diags, "text source must be \"anchor\" or \"edge\"");
                        return Ok(None);
                    }
                },
            };
            let mut text = String::new();
            // v383: align (optional) — "top_left" | "center" | "mid_left"
            let align = match get("align") {
                None => TextAlign::TopLeft,
                Some(n) => match &n.val {
                    jsonc::Val::Str(s) if s == "top_left" => TextAlign::TopLeft,
                    jsonc::Val::Str(s) if s == "center" => TextAlign::Center,
                    jsonc::Val::Str(s) if s == "mid_left" => TextAlign::MidLeft,
                    _ => {
                        prim_diag(file, n.pos, id, diags, "text align must be top_left, center or mid_left");
                        return Ok(None);
                    }
                },
            };
            let plate = opt_col!("plate")?;
            let plate_stroke = opt_col!("plate_stroke")?;
            if source == TextSource::Literal {
                match get("text") {
                    Some(n) => match &n.val {
                        jsonc::Val::Str(s) if !s.trim().is_empty() => text = s.clone(),
                        _ => {
                            prim_diag(file, p.pos, id, diags, "literal text must be a non-empty string");
                            return Ok(None);
                        }
                    },
                    None => {
                        prim_diag(file, p.pos, id, diags, "text needs \"text\" or source \"anchor\"");
                        return Ok(None);
                    }
                }
            }
            let color = req_col!("color", [230, 230, 230, 255])?;
            // Row 21: the law-8 floor for CONSTANT text colors (a literal or
            // a constant-folded `=#hex`) against the theme's FINAL resolved
            // surfaces (the same machinery the token floor uses). A binding
            // that reads runtime state (`$hover`, `$vm.*`, a var) is not
            // floored at resolve time — authors wrap it in `ensure_contrast`
            // (the token machinery's own answer); the "never the sole carrier
            // of meaning" rule (§ 11.5) keeps the exempt decoration honest.
            // Pinned both ways by `v800_theme_text_floor_constant_vs_bound`.
            if let expr::Ex::Color(c) = &color {
                if let Some(ratio) = floors
                    .iter()
                    .map(|bg| {
                        // v1018 (card t_4c2d282a): composite before judging —
                        // an 8-digit `#rrggbbaa` literal text color carries
                        // alpha and would otherwise slip the floor (sibling of
                        // the resolver token-pairs fix).
                        crate::kit::composited_contrast_ratio(expr::to_color32(*c), *bg)
                    })
                    .reduce(f32::min)
                {
                    if ratio < super::FLOOR_RATIO {
                        // The row's diag text carries NO element wrapper.
                        diags.push(Diag::new(
                            file,
                            p.pos,
                            format!(
                                "overlay text ratio {:.2} < {:.2} vs panel_fill",
                                ratio,
                                super::FLOOR_RATIO
                            ),
                        ));
                        return Ok(None);
                    }
                }
            }
            Ok(Some(Prim::Text {
                x: req_num!("x", 0.0)?,
                y: req_num!("y", 0.0)?,
                source,
                text,
                size: opt_num!("size", 12.0)?,
                color,
                align,
                plate,
                plate_stroke,
            }))
        }
        "image" => {
            let src = match get("src") {
                Some(n) => match &n.val {
                    jsonc::Val::Str(s) => {
                        if !valid_image_name(s) {
                            prim_diag(
                                file,
                                n.pos,
                                id,
                                diags,
                                &format!(
                                    "image \"{s}\" is not a valid asset name ([a-z0-9_.-], no \"..\", .png)"
                                ),
                            );
                            return Ok(None);
                        }
                        s.clone()
                    }
                    _ => {
                        prim_diag(file, n.pos, id, diags, "image src must be a string");
                        return Ok(None);
                    }
                },
                None => {
                    prim_diag(file, p.pos, id, diags, "image needs \"src\"");
                    return Ok(None);
                }
            };
            let fit = match get("fit") {
                None => Fit::Stretch,
                Some(n) => match &n.val {
                    jsonc::Val::Str(s) if s == "fit" => Fit::Fit,
                    jsonc::Val::Str(s) if s == "tile" => Fit::Tile,
                    jsonc::Val::Str(s) if s == "stretch" => Fit::Stretch,
                    _ => {
                        prim_diag(file, n.pos, id, diags, "image fit must be fit|tile|stretch");
                        return Ok(None);
                    }
                },
            };
            Ok(Some(Prim::Image {
                x: req_num!("x", 0.0)?,
                y: req_num!("y", 0.0)?,
                w: req_num!("w", 0.0)?,
                h: req_num!("h", 0.0)?,
                src,
                fit,
            }))
        }
        other => {
            prim_diag(file, p.pos, id, diags, &format!("unknown primitive \"{other}\""));
            Ok(None)
        }
    }
}

/// Asset-name rule (§ 11.5): `[a-z0-9_.-]{1,64}`, no `..`, PNG only.
fn valid_image_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && !s.contains("..")
        && s.ends_with(".png")
        && s.chars().all(|c| {
            c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '.' || c == '-'
        })
}

// --- diag plumbing (element/anchor/prim failures DROP the element; the
// block survives — rows 17/19/21 shape) --------------------------------------

fn elem_diag(file: &str, pos: jsonc::Pos, diags: &mut Vec<Diag>, id: &str, msg: &str) {
    diags.push(Diag::new(file, pos, format!("overlay element \"{id}\": {msg}")));
}

fn anchor_diag(file: &str, pos: jsonc::Pos, id: &str, diags: &mut Vec<Diag>, msg: &str) {
    elem_diag(file, pos, diags, id, msg);
}

fn bind_diag(file: &str, pos: jsonc::Pos, id: &str, what: &str, diags: &mut Vec<Diag>, msg: &str) {
    diags.push(Diag::new(file, pos, format!("overlay element \"{id}\": {what}: {msg}")));
}

fn prim_diag(file: &str, pos: jsonc::Pos, id: &str, diags: &mut Vec<Diag>, msg: &str) {
    elem_diag(file, pos, diags, id, msg);
}

/// The skins block: kind-level validation (unknown kinds warn+ignore — the
/// unchanged policy; a bad value drops that skin, the rest survive).
fn resolve_skins_block(
    file: &str,
    m: &jsonc::Member,
    floors: &[Color32],
    diags: &mut Vec<Diag>,
) -> Option<SkinsDoc> {
    let jsonc::Val::Obj(members) = &m.node.val else {
        diags.push(Diag::new(
            file,
            m.node.pos,
            format!("skins must be an object, got {} — ignored", m.node.kind()),
        ));
        return None;
    };
    let mut doc = SkinsDoc::default();
    for km in members {
        if !SKIN_KINDS.contains(&km.key.as_str()) {
            diags.push(Diag::new(
                file,
                km.key_pos,
                format!("unknown skin \"{}\" — ignored", km.key),
            ));
            continue;
        }
        match resolve_skin(file, km, &km.key, floors, diags) {
            Ok(Some(s)) => {
                doc.needs_vm |= skin_needs_vm(&s);
                match km.key.as_str() {
                    "fader" => doc.fader = Some(s),
                    "knob" => doc.knob = Some(s),
                    "toggle" => doc.toggle = Some(s),
                    "led" => doc.led = Some(s),
                    "spectrum" => doc.spectrum = Some(s),
                    "meter" => doc.meter = Some(s),
                    _ => unreachable!(),
                }
            }
            Ok(None) => {}
            Err(()) => {
                // Row 16 shape for skins: the skin dies, the block lives.
            }
        }
    }
    if doc.is_empty() {
        None
    } else {
        Some(doc)
    }
}

fn skin_needs_vm(s: &Skin) -> bool {
    let chrome = match &s.chrome {
        Some(Chrome::Vector { fill, stroke, .. }) => {
            ex_needs_vm(fill) || stroke.as_ref().is_some_and(ex_needs_vm)
        }
        _ => false,
    };
    chrome || s.paint.iter().any(prim_needs_vm)
}

fn resolve_skin(
    file: &str,
    km: &jsonc::Member,
    kind: &str,
    floors: &[Color32],
    diags: &mut Vec<Diag>,
) -> Result<Option<Skin>, ()> {
    let jsonc::Val::Obj(members) = &km.node.val else {
        diags.push(Diag::new(
            file,
            km.node.pos,
            format!("skin \"{kind}\" must be an object, got {} — ignored", km.node.kind()),
        ));
        return Ok(None);
    };
    let get = |k: &str| members.iter().find(|m| m.key == k).map(|m| &m.node);
    let warn = |diags: &mut Vec<Diag>, pos: jsonc::Pos, msg: String| {
        diags.push(Diag::new(file, pos, format!("skin \"{kind}\": {msg}")));
    };
    let mut chrome = None;
    if let Some(c) = get("chrome") {
        let jsonc::Val::Obj(cm) = &c.val else {
            warn(diags, c.pos, format!("chrome must be an object, got {} — ignored", c.kind()));
            return Ok(None);
        };
        let cget = |k: &str| cm.iter().find(|m| m.key == k).map(|m| &m.node);
        if let Some(src) = cget("src") {
            let jsonc::Val::Str(s) = &src.val else {
                warn(diags, src.pos, "chrome src must be a string".into());
                return Ok(None);
            };
            if !valid_image_name(s) {
                warn(diags, src.pos, format!("image \"{s}\" is not a valid asset name"));
                return Ok(None);
            }
            let fit = match cget("fit") {
                None => Fit::Stretch,
                Some(n) => match &n.val {
                    jsonc::Val::Str(s) if s == "fit" => Fit::Fit,
                    jsonc::Val::Str(s) if s == "tile" => Fit::Tile,
                    jsonc::Val::Str(s) if s == "stretch" => Fit::Stretch,
                    _ => {
                        warn(diags, n.pos, "fit must be fit|tile|stretch".into());
                        return Ok(None);
                    }
                },
            };
            chrome = Some(Chrome::Image { src: s.clone(), fit });
        } else {
            let fill = match cget("fill") {
                Some(n) => match parse_binding(file, n, kind, "chrome.fill", diags)? {
                    Some(ex) => ex,
                    None => return Ok(None),
                },
                None => expr::Ex::Color([60, 60, 66, 255]),
            };
            let stroke = match cget("stroke") {
                Some(n) => match parse_binding(file, n, kind, "chrome.stroke", diags)? {
                    Some(ex) => Some(ex),
                    None => return Ok(None),
                },
                None => None,
            };
            let width = match cget("stroke_width") {
                Some(n) => match &n.val {
                    jsonc::Val::Num(v) if v.is_finite() => *v as f32,
                    _ => 1.0,
                },
                None => 1.0,
            };
            let radius = match cget("radius") {
                Some(n) => match &n.val {
                    jsonc::Val::Num(v) if v.is_finite() => *v as f32,
                    _ => 2.0,
                },
                None => 2.0,
            };
            chrome = Some(Chrome::Vector { fill, stroke, width, radius });
        }
    }
    let indicator = match get("indicator") {
        None => None,
        Some(n) => match &n.val {
            jsonc::Val::Str(s) if s == "cap" => Some(Indicator::Cap),
            jsonc::Val::Str(s) if s == "pointer" => Some(Indicator::Pointer),
            jsonc::Val::Null => None,
            _ => {
                warn(diags, n.pos, "indicator must be \"cap\", \"pointer\" or null".into());
                return Ok(None);
            }
        },
    };
    // v900: `hide_base_indicator` was retired by v392 `replace` — no painter
    // ever read it (the opaque chrome covers the base incidentally). Old
    // themes keep loading: the key is accepted for ANY value, ignored, and
    // answered with one deprecation diag. The skin itself is never dropped.
    if let Some(n) = get("hide_base_indicator") {
        warn(
            diags,
            n.pos,
            "hide_base_indicator is deprecated and ignored — use \"replace\": true to cover the base widget".into(),
        );
    }
    // v392 (ANALOG-S3): `paint` — the overlay primitive grammar, capped.
    // Over the cap the SKIN dies (stated), the block lives (the row-16
    // shape for skins).
    let mut paint: Vec<Prim> = Vec::new();
    if let Some(pn) = get("paint") {
        let jsonc::Val::Arr(items) = &pn.val else {
            warn(diags, pn.pos, format!("paint must be an array, got {} — ignored", pn.kind()));
            return Ok(None);
        };
        if items.len() > SKIN_PRIM_CAP {
            warn(
                diags,
                pn.pos,
                format!("paint budget exceeded: {} > {SKIN_PRIM_CAP} primitives — ignored", items.len()),
            );
            return Ok(None);
        }
        let id = format!("skins.{kind}");
        for it in items {
            match resolve_prim(file, it, &id, floors, diags) {
                Ok(Some(pr)) => paint.push(pr),
                Ok(None) => return Ok(None),
                Err(()) => return Err(()),
            }
        }
    }
    let replace = match get("replace") {
        None => false,
        Some(n) => match &n.val {
            jsonc::Val::Bool(b) => *b,
            _ => {
                warn(diags, n.pos, "replace expects a boolean".into());
                return Ok(None);
            }
        },
    };
    // v397 (ANALOG-S7): the data-surface kinds (spectrum / meter) take only
    // paint[] + the engine toggles. A chrome would cover the bars, an
    // indicator / replace has no base widget to act on — each is a
    // stated rejection of THAT skin (never a silent hole; the block lives).
    let is_data = DATA_SKIN_KINDS.contains(&kind);
    if is_data && (chrome.is_some() || indicator.is_some() || replace) {
        warn(
            diags,
            km.node.pos,
            "spectrum/meter skins take only paint, mask and trace (no chrome, indicator or replace) — ignored"
                .into(),
        );
        return Ok(None);
    }
    let mask_ladder = match get("mask") {
        None => false,
        Some(n) => match &n.val {
            jsonc::Val::Str(s) if s == "ladder" && is_data => true,
            jsonc::Val::Null => false,
            _ => {
                warn(
                    diags,
                    n.pos,
                    "mask must be \"ladder\" and only exists on skins.spectrum / skins.meter — ignored".into(),
                );
                return Ok(None);
            }
        },
    };
    let trace_phosphor = match get("trace") {
        None => false,
        Some(n) => match &n.val {
            jsonc::Val::Str(s) if s == "phosphor" && kind == "spectrum" => true,
            jsonc::Val::Null => false,
            _ => {
                warn(
                    diags,
                    n.pos,
                    "trace must be \"phosphor\" and only exists on skins.spectrum — ignored".into(),
                );
                return Ok(None);
            }
        },
    };
    // A replaced base needs SOMETHING to draw the control in its place —
    // a skin that hides everything and paints nothing is a silent hole.
    if replace && chrome.is_none() && paint.is_empty() && indicator.is_none() {
        warn(
            diags,
            km.node.pos,
            "replace needs a chrome, paint or indicator (nothing would draw the control) — ignored".into(),
        );
        return Ok(None);
    }
    Ok(Some(Skin {
        chrome,
        indicator,
        paint,
        replace,
        mask_ladder,
        trace_phosphor,
    }))
}

// ---------------------------------------------------------------------------
// The read-only view-model (§ 11.3) — POD, capped, no names/paths/handles.
// ---------------------------------------------------------------------------

/// Seam `$kind` values (v390): which control the skin paints. 0..=2 match
/// the mixer's `KIND_VOL/GAIN/PAN`; 3 = the master fader; 4 = anything else
/// (toggle / led / fx param row — `$unity` reads 0 there).
pub const SEAM_KIND_VOL: u8 = 0;
pub const SEAM_KIND_GAIN: u8 = 1;
pub const SEAM_KIND_PAN: u8 = 2;
pub const SEAM_KIND_MASTER: u8 = 3;
pub const SEAM_KIND_OTHER: u8 = 4;

/// Seam context for a skin paint: the widget's own normalized value and
/// (toggle/led seams) the track state the lamp may bind.
#[derive(Clone, Copy, Debug)]
pub struct SeamVars {
    pub norm: f32,
    pub mute: bool,
    pub solo: bool,
    pub rec: bool,
    pub selected: bool,
    /// The track color as already painted (unmultiplied RGBA).
    pub color: [u8; 4],
    /// v390 (`$hover`): the base widget's own `Response::hovered()`.
    pub hover: bool,
    /// v390 (`$active`): pressed / being dragged (from the base Response).
    pub active: bool,
    /// v390 (`$kind`): one of the `SEAM_KIND_*` values.
    pub kind: u8,
    /// v390 (`$unity`): the slider-travel fraction (0..1) of the control's
    /// unity / centre notch — read from the same helpers the readouts use;
    /// 0 for kinds with no scale.
    pub unity: f32,
    /// v390 (`$rect.x/.y/.w/.h`): the skin's own widget rect, filled in by
    /// `skin_paint` (callers leave it default).
    pub rect: [f32; 4],
}

impl Default for SeamVars {
    fn default() -> Self {
        SeamVars {
            norm: 0.0,
            mute: false,
            solo: false,
            rec: false,
            selected: false,
            color: [0; 4],
            hover: false,
            active: false,
            kind: SEAM_KIND_OTHER,
            unity: 0.0,
            rect: [0.0; 4],
        }
    }
}

impl SeamVars {
    /// v390: read `$hover` / `$active` off the base widget's Response
    /// (read-only — registers no interaction).
    pub fn with_response(mut self, r: &egui::Response) -> Self {
        self.hover = r.hovered();
        self.active = r.dragged() || r.is_pointer_button_down_on();
        self
    }
}

/// The binding context one element iteration (or skin seam) evaluates
/// against: the VM, the iteration vars, the resolved anchor points and the
/// seam vars. READ-ONLY by construction — no `&mut`, no command channel.
pub struct BindCtx<'a> {
    pub vm: &'a OverlayVm,
    /// `for: "edges"` iteration: (src, dst, kind).
    pub iter: Option<(u16, u16, u8)>,
    /// v338: `for: "tracks"` iteration — the track index this iteration
    /// paints (`$track` / `$track.<field>` bindings resolve through it).
    pub track_idx: Option<u16>,
    /// Resolved anchor points of this iteration (`$a[0].x` …).
    pub anchors: [Option<Pos2>; 2],
    /// v383: each anchor's live scale factor (`$a[i].k`; 1.0 when the
    /// anchor declares no `scale_to`).
    pub anchor_k: [f32; 2],
    /// v383: `$a[i].kc` — `anchor_k` capped at [`ANCHOR_KC_CAP`].
    pub anchor_kc: [f32; 2],
    /// The FIRST anchor's resolved track (the `source: "anchor"` text
    /// label copy rides it; None = no track surface this iteration).
    pub anchor_track: Option<u16>,
    /// v1291: that surface's width, the room a track's name has.
    pub anchor_w: f32,
    /// Skin-seam context (None for overlay elements).
    pub seam: Option<SeamVars>,
}

/// One track's snapshot row (§ 11.3 — SAFE fields only). Rects default to
/// `Rect::NOTHING` = "absent this frame" (the anchor resolver filters it).
#[derive(Clone, Copy, Debug)]
pub struct VmTrack {
    pub idx: u16,
    /// The track color the base UI ALREADY paints (a read, never a write).
    pub color: [u8; 4],
    /// Bitset: bit0 selected, bit1 mute, bit2 solo, bit3 rec_arm.
    pub flags: u8,
    /// Fader / gain / pan normalized 0..1, derived through the SAME
    /// helpers the dB readouts use.
    pub fader: f32,
    pub gain: f32,
    pub pan: f32,
    /// Painted rects (column/head/fader/gain/pan/strip).
    pub column: Rect,
    pub head: Rect,
    pub fader_r: Rect,
    pub gain_r: Rect,
    pub pan_r: Rect,
    pub strip_r: Rect,
}

impl Default for VmTrack {
    fn default() -> Self {
        Self {
            idx: 0,
            color: [0, 0, 0, 0],
            flags: 0,
            fader: 0.0,
            gain: 0.0,
            pan: 0.0,
            column: Rect::NOTHING,
            head: Rect::NOTHING,
            fader_r: Rect::NOTHING,
            gain_r: Rect::NOTHING,
            pan_r: Rect::NOTHING,
            strip_r: Rect::NOTHING,
        }
    }
}

impl VmTrack {
    pub const F_SELECTED: u8 = 1;
    pub const F_MUTE: u8 = 2;
    pub const F_SOLO: u8 = 4;
    pub const F_REC: u8 = 8;
    /// v358 (ANALOG-2): the pointer is over this track's strip/column —
    /// the cable emphasis reads it beside `F_SELECTED`.
    pub const F_HOVER: u8 = 16;

    pub fn hover(self) -> bool {
        self.flags & Self::F_HOVER != 0
    }
    pub fn selected(self) -> bool {
        self.flags & Self::F_SELECTED != 0
    }
    pub fn mute(self) -> bool {
        self.flags & Self::F_MUTE != 0
    }
    pub fn solo(self) -> bool {
        self.flags & Self::F_SOLO != 0
    }
    pub fn rec_arm(self) -> bool {
        self.flags & Self::F_REC != 0
    }
}

/// Edge kinds (§ 11.3): master-bound route, track-level sidechain, per-effect
/// (slot) sidechain listener (built from `VmInput::slot_sc`, v358; pinned by
/// `v383_labels_name_every_cable_declutter_hot_first_and_never_overprint`),
/// and track→track route (below).
pub const EDGE_KIND_MASTER: u8 = 0;
pub const EDGE_KIND_SC: u8 = 1;
pub const EDGE_KIND_SLOT: u8 = 2;
/// v358 (ANALOG-2): a track→track ROUTE edge (the v186 destination mask).
/// v331 filed these under `EDGE_KIND_MASTER` with a real `dst`; the cable
/// theme needs to tell a route from a master-bound edge, so they get
/// their own kind. `EDGE_KIND_MASTER` now means ONLY master-bound edges
/// (`dst == EDGE_MASTER`).
pub const EDGE_KIND_ROUTE: u8 = 3;

/// One topology edge — INDICES ONLY, never names (§ 11.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VmEdge {
    pub src: u16,
    pub dst: u16,
    pub kind: u8,
}

/// One recorded painted param row (§ 11.3), from the shared
/// `fxgui::param_row` renderer. `track` is the owning track (hosted params
/// windows are track-scoped; the script-only master chain has no hosted
/// rows). `kind` is [`PARAM_KIND_SLIDER`] or [`PARAM_KIND_PICKER`]. `norm`
/// is the post-edit value in 0..=1 (log-aware for sliders, choice position
/// for pickers).
#[derive(Clone, Copy, Debug)]
pub struct VmParam {
    pub track: u16,
    pub kind: u8,
    pub norm: f32,
    pub rect: Rect,
    /// v2670: the PARAMETERS window the row is in; several can be open.
    pub win: Id,
}

/// The master section's published state (§ 11.3): level/peak normalized
/// 0..1 off the SAME published meter state the meter bars paint, fader
/// 0..1.
#[derive(Clone, Copy, Debug, Default)]
pub struct VmMaster {
    pub level: f32,
    pub peak: f32,
    pub fader: f32,
}

/// The once-per-frame snapshot. Every field POD; caps enforced at build.
#[derive(Clone, Debug, Default)]
pub struct OverlayVm {
    pub tracks: Vec<VmTrack>,
    pub edges: Vec<VmEdge>,
    /// v358: the cable count exceeds [`CABLE_DENSE_CAP`] — the density
    /// fallback (`$dense`): a theme draws hot (selected/hovered) cables
    /// only. Engine-owned so every theme falls back at the SAME cap.
    pub dense: bool,
    pub params: Vec<VmParam>,
    pub master: VmMaster,
}

/// One track's six recorded rects (the builder input, § 11.2).
#[derive(Clone, Copy, Debug)]
pub struct TrackRects {
    pub column: Rect,
    pub head: Rect,
    pub fader: Rect,
    pub gain: Rect,
    pub pan: Rect,
    pub strip: Rect,
}

impl Default for TrackRects {
    fn default() -> Self {
        Self {
            column: Rect::NOTHING,
            head: Rect::NOTHING,
            fader: Rect::NOTHING,
            gain: Rect::NOTHING,
            pan: Rect::NOTHING,
            strip: Rect::NOTHING,
        }
    }
}

/// The VM builder input — plain data, no App/Engine references (theme/
/// stays decoupled; ui.rs collects the inputs).
pub struct VmInput<'a> {
    /// Per-track sidechain send masks (Engine::sc_send).
    pub sc: &'a [u128],
    /// Per-track route destination masks + master flags (Engine::
    /// track_route / track_route_master — the v186 getters).
    pub routes: &'a [u128],
    pub route_master: &'a [bool],
    /// v358: per-track OR of the per-effect SC pick masks (the slot-level
    /// sidechain listeners — what `sc_slot_listeners` reads).
    pub slot_sc: &'a [u128],
}

/// Build the edge list from the REAL routing topology (§ 11.3): SC sends
/// (src → dst, kind Sc) + master-bound routes (src → EDGE_MASTER, kind
/// Master). Capped at [`MAX_EDGES`]; `truncated` reports the cap hit (pin
/// `v331_vm_edges_follow_engine`). The production caller does not echo it yet.
pub fn build_edges(input: &VmInput, n: usize) -> (Vec<VmEdge>, bool) {
    let mut out: Vec<VmEdge> = Vec::new();
    let mut truncated = false;
    let n = n.min(crate::audio::MAX_LOOPS);
    for t in 0..n {
        // SC sends: every source bit keys track t.
        let mut m = input.sc.get(t).copied().unwrap_or(0);
        while m != 0 {
            let b = m.trailing_zeros() as usize;
            m &= m - 1;
            if b < n {
                if out.len() >= MAX_EDGES {
                    truncated = true;
                    break;
                }
                out.push(VmEdge { src: b as u16, dst: t as u16, kind: EDGE_KIND_SC });
            }
        }
        if truncated {
            break;
        }
        // v358: per-effect (slot) SC listeners — kind Slot, src → dst.
        let mut sl = input.slot_sc.get(t).copied().unwrap_or(0);
        while sl != 0 {
            let b = sl.trailing_zeros() as usize;
            sl &= sl - 1;
            if b < n {
                if out.len() >= MAX_EDGES {
                    truncated = true;
                    break;
                }
                out.push(VmEdge { src: b as u16, dst: t as u16, kind: EDGE_KIND_SLOT });
            }
        }
        if truncated {
            break;
        }
        // Master-bound routes.
        if input.route_master.get(t).copied().unwrap_or(false) {
            if out.len() >= MAX_EDGES {
                truncated = true;
                break;
            }
            out.push(VmEdge { src: t as u16, dst: EDGE_MASTER, kind: EDGE_KIND_MASTER });
        }
        // Track→track route edges: v358 gives them their own kind
        // (EDGE_KIND_ROUTE) — v331 filed them under Master, which made a
        // route and a master-bound edge indistinguishable to a theme.
        let mut r = input.routes.get(t).copied().unwrap_or(0);
        while r != 0 {
            let b = r.trailing_zeros() as usize;
            r &= r - 1;
            if b < n {
                if out.len() >= MAX_EDGES {
                    truncated = true;
                    break;
                }
                out.push(VmEdge { src: t as u16, dst: b as u16, kind: EDGE_KIND_ROUTE });
            }
        }
        if truncated {
            break;
        }
    }
    (out, truncated)
}

/// v358 (ANALOG-2): how many CABLES the edge list holds (every edge but
/// the master-bound ones). The density fallback's single count.
pub fn cable_count(edges: &[VmEdge]) -> usize {
    edges
        .iter()
        .filter(|e| e.kind != EDGE_KIND_MASTER || e.dst != EDGE_MASTER)
        .count()
}

// ---------------------------------------------------------------------------
// Binding evaluation — the EXISTING expression language + the `$vm.*` path
// resolver (the parser's additive dotted/bracketed paths, v331).
// ---------------------------------------------------------------------------

/// Resolve one `$path` binding against the context. Paths:
/// `vm.track[i].<field>`, `vm.edges[k].{src,dst,kind}`,
/// `vm.master.{level,peak,fader}`, `vm.params[j].{norm,track}`,
/// `a[i].{x,y}` (resolved anchor points), `src`/`dst`/`kind` (iteration),
/// `norm`/`mute`/`solo`/`rec`/`selected`/`color`/`hover`/`active`/`kind`/
/// `unity`/`rect.{x,y,w,h}` (seam). Anything else is
/// an error (the element/seam degrades with a diag — never a panic).
pub fn vm_lookup(name: &str, ctx: &BindCtx) -> Result<expr::Value, String> {
    // v392 (ANALOG-S3): the SEAM fast path — a skin paint evaluates ~10
    // bindings per primitive x up to 12 primitives x 6 controls x 64
    // strips, and the seam names are the whole vocabulary there (no
    // iteration / track context, no anchors). Resolving them FIRST skips
    // the `vm.` / `a[i]` prefix probes; with iter + track_idx both None the
    // fall-through order could never have reached them earlier, so this is
    // behavior-identical (a non-seam name still falls through below).
    if let (Some(s), None, None) = (ctx.seam, ctx.iter, ctx.track_idx) {
        let v = match name {
            "norm" => Some(expr::Value::Num(s.norm as f64)),
            "hover" => Some(expr::Value::Bool(s.hover)),
            "active" => Some(expr::Value::Bool(s.active)),
            "mute" => Some(expr::Value::Bool(s.mute)),
            "solo" => Some(expr::Value::Bool(s.solo)),
            "rec" => Some(expr::Value::Bool(s.rec)),
            "selected" => Some(expr::Value::Bool(s.selected)),
            "color" => Some(expr::Value::Color(s.color)),
            "kind" => Some(expr::Value::Num(s.kind as f64)),
            "unity" => Some(expr::Value::Num(s.unity as f64)),
            "rect.x" => Some(expr::Value::Num(s.rect[0] as f64)),
            "rect.y" => Some(expr::Value::Num(s.rect[1] as f64)),
            "rect.w" => Some(expr::Value::Num(s.rect[2] as f64)),
            "rect.h" => Some(expr::Value::Num(s.rect[3] as f64)),
            _ => None,
        };
        if let Some(v) = v {
            return Ok(v);
        }
    }
    let vm = ctx.vm;
    if let Some(rest) = name.strip_prefix("vm.") {
        if let Some((idx, tail)) = bracket(rest, "track") {
            let t = vm
                .tracks
                .get(idx)
                .ok_or_else(|| format!("no track {idx} in the view-model"))?;
            return track_field(t, tail);
        }
        if let Some((idx, tail)) = bracket(rest, "edges") {
            let e = vm
                .edges
                .get(idx)
                .ok_or_else(|| format!("no edge {idx} in the view-model"))?;
            return Ok(match tail {
                "src" => expr::Value::Num(e.src as f64),
                "dst" => expr::Value::Num(e.dst as f64),
                "kind" => expr::Value::Num(e.kind as f64),
                _ => return Err(format!("unknown edge field \"{tail}\"")),
            });
        }
        return match rest {
            "master.level" => Ok(expr::Value::Num(vm.master.level as f64)),
            "master.peak" => Ok(expr::Value::Num(vm.master.peak as f64)),
            "master.fader" => Ok(expr::Value::Num(vm.master.fader as f64)),
            _ => {
                if let Some((idx, tail)) = bracket(rest, "params") {
                    let p = vm
                        .params
                        .get(idx)
                        .ok_or_else(|| format!("no param {idx} in the view-model"))?;
                    return Ok(match tail {
                        "norm" => expr::Value::Num(p.norm as f64),
                        "track" => expr::Value::Num(p.track as f64),
                        _ => return Err(format!("unknown param field \"{tail}\"")),
                    });
                }
                Err(format!("unknown binding \"${name}\""))
            }
        };
    }
    if let Some((idx, tail)) = bracket(name, "a") {
        let p = ctx
            .anchors
            .get(idx)
            .and_then(|o| *o)
            .ok_or_else(|| format!("anchor {idx} is not resolved this frame"))?;
            // ^^^ the anchors array holds at most 2 entries.
        return Ok(match tail {
            "x" => expr::Value::Num(p.x as f64),
            "y" => expr::Value::Num(p.y as f64),
            "k" => expr::Value::Num(ctx.anchor_k.get(idx).copied().unwrap_or(1.0) as f64),
            "kc" => expr::Value::Num(ctx.anchor_kc.get(idx).copied().unwrap_or(1.0) as f64),
            _ => return Err(format!("unknown anchor field \"{}\"", tail)),
        });
    }
    // Iteration context (for: "edges").
    if let Some((src, dst, kind)) = ctx.iter {
        match name {
            "src" => return Ok(expr::Value::Num(src as f64)),
            "dst" => return Ok(expr::Value::Num(dst as f64)),
            "kind" => return Ok(expr::Value::Num(kind as f64)),
            // v358 (ANALOG-2): the cable family — kind predicates + the
            // emphasis/density gates, all derived from the SAME snapshot
            // (never new state): hot = either end's track is selected or
            // under the pointer; dense = past CABLE_DENSE_CAP; show =
            // the density fallback (hot-only once dense).
            "is_sc" => return Ok(expr::Value::Bool(kind == EDGE_KIND_SC)),
            "is_slot" => return Ok(expr::Value::Bool(kind == EDGE_KIND_SLOT)),
            "is_route" => return Ok(expr::Value::Bool(kind == EDGE_KIND_ROUTE)),
            "hot" | "show" | "dense" => {
                let hot = edge_is_hot(ctx.vm, src, dst);
                return Ok(expr::Value::Bool(match name {
                    "hot" => hot,
                    "dense" => ctx.vm.dense,
                    _ => !ctx.vm.dense || hot,
                }));
            }
            _ => {}
        }
    }
    // v338: iteration context (for: "tracks") — `$track` binds the index,
    // `$track.<field>` binds any VmTrack field (the SAME table the
    // `$vm.track[i]` paths read: color, flags, fader/gain/pan, rect.*).
    if let Some(t) = ctx.track_idx {
        if name == "track" {
            return Ok(expr::Value::Num(t as f64));
        }
        if let Some(tail) = name.strip_prefix("track.") {
            if let Some(tr) = ctx.vm.tracks.get(t as usize) {
                return track_field(tr, tail);
            }
        }
    }
    // Seam context (skin paints).
    if let Some(s) = ctx.seam {
        return match name {
            "norm" => Ok(expr::Value::Num(s.norm as f64)),
            "mute" => Ok(expr::Value::Bool(s.mute)),
            "solo" => Ok(expr::Value::Bool(s.solo)),
            "rec" => Ok(expr::Value::Bool(s.rec)),
            "selected" => Ok(expr::Value::Bool(s.selected)),
            "color" => Ok(expr::Value::Color(s.color)),
            "hover" => Ok(expr::Value::Bool(s.hover)),
            "active" => Ok(expr::Value::Bool(s.active)),
            "kind" => Ok(expr::Value::Num(s.kind as f64)),
            "unity" => Ok(expr::Value::Num(s.unity as f64)),
            "rect.x" => Ok(expr::Value::Num(s.rect[0] as f64)),
            "rect.y" => Ok(expr::Value::Num(s.rect[1] as f64)),
            "rect.w" => Ok(expr::Value::Num(s.rect[2] as f64)),
            "rect.h" => Ok(expr::Value::Num(s.rect[3] as f64)),
            _ => Err(format!("unknown binding \"${name}\"")),
        };
    }
    Err(format!("unknown binding \"${name}\""))
}

/// Split `name[i].tail` — the index must be digits; the tail is the rest.
fn bracket<'a>(name: &'a str, pre: &str) -> Option<(usize, &'a str)> {
    let rest = name.strip_prefix(pre)?;
    let rest = rest.strip_prefix('[')?;
    let end = rest.find(']')?;
    let digits = &rest[..end];
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let idx: usize = digits.parse().ok()?;
    let tail = rest[end + 1..].strip_prefix('.')?;
    Some((idx, tail))
}

fn track_field(t: &VmTrack, tail: &str) -> Result<expr::Value, String> {
    let (field, sub) = match tail.split_once('.') {
        Some((f, s)) => (f, Some(s)),
        None => (tail, None),
    };
    match field {
        "idx" => Ok(expr::Value::Num(t.idx as f64)),
        "color" => Ok(expr::Value::Color(t.color)),
        "selected" => Ok(expr::Value::Bool(t.selected())),
        "mute" => Ok(expr::Value::Bool(t.mute())),
        "solo" => Ok(expr::Value::Bool(t.solo())),
        "rec_arm" => Ok(expr::Value::Bool(t.rec_arm())),
        "hover" => Ok(expr::Value::Bool(t.hover())),
        "fader" => Ok(expr::Value::Num(t.fader as f64)),
        "gain" => Ok(expr::Value::Num(t.gain as f64)),
        "pan" => Ok(expr::Value::Num(t.pan as f64)),
        "rect" => {
            let sub = sub.ok_or_else(|| "rect needs a surface name".to_string())?;
            let (surface, field) = sub
                .split_once('.')
                .ok_or_else(|| format!("rect needs \"<surface>.<field>\", got \"{sub}\""))?;
            let r = match surface {
                "column" => t.column,
                "head" => t.head,
                "fader" => t.fader_r,
                "gain" => t.gain_r,
                "pan" => t.pan_r,
                "strip" => t.strip_r,
                _ => return Err(format!("unknown rect \"{surface}\"")),
            };
            Ok(match field {
                "x" => expr::Value::Num(r.min.x as f64),
                "y" => expr::Value::Num(r.min.y as f64),
                "w" => expr::Value::Num(r.width() as f64),
                "h" => expr::Value::Num(r.height() as f64),
                "cx" => expr::Value::Num(r.center().x as f64),
                "cy" => expr::Value::Num(r.center().y as f64),
                _ => return Err(format!("unknown rect field \"{field}\"")),
            })
        }
        _ => Err(format!("unknown track field \"{field}\"")),
    }
}

/// Evaluate one expression against the context (the EXISTING evaluator —
/// same closed function set, same finite guards).
pub fn eval_ex(ex: &expr::Ex, ctx: &BindCtx) -> Result<expr::Value, String> {
    expr::eval(ex, &mut |name| vm_lookup(name, ctx))
}

fn eval_num(ex: &expr::Ex, ctx: &BindCtx) -> Result<f64, String> {
    match eval_ex(ex, ctx)? {
        expr::Value::Num(n) => Ok(n),
        o => Err(format!("needs a number, got {}", o.type_name())),
    }
}

fn eval_col(ex: &expr::Ex, ctx: &BindCtx) -> Result<[u8; 4], String> {
    match eval_ex(ex, ctx)? {
        expr::Value::Color(c) => Ok(c),
        o => Err(format!("needs a color, got {}", o.type_name())),
    }
}

fn eval_bool(ex: &expr::Ex, ctx: &BindCtx) -> Result<bool, String> {
    match eval_ex(ex, ctx)? {
        expr::Value::Bool(b) => Ok(b),
        o => Err(format!("needs a boolean, got {}", o.type_name())),
    }
}

// ---------------------------------------------------------------------------
// The paint pass (§ 11.2 layers; § 11.5 clip contract).
// ---------------------------------------------------------------------------

/// The frame's recorded anchor rects (§ 11.2 registry — ui.rs fills this
/// from the extended `MixGeom` family + the param-row recorder).
pub struct AnchorGeom<'a> {
    pub column: &'a [Rect],
    pub head: &'a [Rect],
    pub fader: &'a [Rect],
    pub gain: &'a [Rect],
    pub pan: &'a [Rect],
    pub strip: &'a [Rect],
    /// v358: the patch-cable jack plates (dock-strip rail / column gap).
    pub strip_jack: &'a [Rect],
    pub column_jack: &'a [Rect],
    /// v358: the mixer panel/page rect recorded this frame (the
    /// `clip: "mixer.view"` surface; `Rect::NOTHING` = no mixer painted).
    pub mixer_view: Rect,
    pub master_meter: Rect,
    pub master_fader: Rect,
    pub params: &'a [VmParam],
}

/// One frame's overlay pass input.
pub struct OverlayFrame<'a> {
    pub ctx: &'a Context,
    pub doc: &'a OverlayDoc,
    pub vm: &'a OverlayVm,
    pub geom: AnchorGeom<'a>,
    /// Paint-time label copies for `source: "anchor"` text (track surfaces
    /// only); None = those prims drop (row-18 shape).
    pub labels: Option<&'a [String]>,
    /// v1291: the short spelling of each track (its name cut short, or
    /// "T3") for the cable labels; an absent entry reads "T3".
    pub tags: &'a [String],
    /// Visible base text/control footprints to exclude from L2 paint.
    /// The resolver's protected-name check (row 19) is independent.
    pub protected: &'a [Rect],
    /// v383: paint-time slot-name copies for per-effect SC cable labels:
    /// `(src track, dst track, effect name)` — one row per script slot of
    /// `dst` that listens to `src`. Names NEVER enter the VM (§ 11.3 label
    /// rule); the labeller reads them here, the same way `labels` rides.
    pub edge_slots: &'a [(u16, u16, String)],
    /// v421: the egui `Id` of the mixer's own floating window (None = the
    /// frame has no such window). Floating windows stacked ABOVE it (or,
    /// while it is docked / hidden, every visible floating window) occlude
    /// the Foreground canvas layer — `covering_window_rects`.
    pub mixer_win: Option<Id>,
    /// v820: the egui `Id` of the MASTER OUT window (None = none exists; a
    /// param row names its own window, `VmParam::win`). The L1 window-side surfaces paint INTO their
    /// owner window's own layer while it is a visible float, so egui orders
    /// them with the window (see `l1_layer`).
    pub master_win: Option<Id>,
}

/// One edge label queued for the declutter pass (v383).
#[derive(Clone, Debug)]
struct PendingLabel {
    content: String,
    pos: Pos2,
    size: f32,
    color: Color32,
    align: TextAlign,
    plate: Option<Color32>,
    stroke: Option<Color32>,
    clip: Rect,
    hot: bool,
}

/// What the pass did (the pins assert these counts).
#[derive(Clone, Debug, Default)]
pub struct PaintStats {
    pub drawn: usize,
    pub dropped: usize,
    /// v383: cable labels painted / declutter-dropped this pass.
    pub labels_drawn: usize,
    pub labels_dropped: usize,
    /// v383: the Foreground popup areas open this frame (the geometric
    /// yield's input; computed once per pass).
    popups: Vec<Rect>,
    /// v383: the dense-frame label gate, computed once per pass (see
    /// [`DENSE_LABEL_MAX_HOT`]); false = edge labels are counted dropped
    /// without composing or laying out a single string.
    labels_open: bool,
    /// v383: edge labels queued by the cable elements; the declutter pass
    /// at the end of `paint` sorts them hot-first and paints the survivors.
    pending: Vec<PendingLabel>,
    // Reused for shapes split by protected footprints; no per-shape allocation.
    canvas_clips: Vec<Rect>,
    /// The first runtime failure message of the pass (once-per-activation
    /// status echo material; None = clean).
    pub first_diag: Option<String>,
}

/// Row 22: the whole pass under `catch_unwind` — a panic skips the pass
/// for this frame, the app continues, the error is stated.
///
/// v355 (card t_f92e1cc9): this IS the wired door — the app's overlay
/// pass call site (ui.rs, the v331 gate) goes through it; the bare
/// `paint` below is the inner pass, wrapped only from here.
pub fn paint_guarded(frame: &OverlayFrame) -> PaintStats {
    // v355: main's panic hook aborts on every panic BEFORE unwinding
    // starts — without this depth marker the catch below could never
    // run in the shipped binary. The hook consults `theme::guarded`.
    let _depth = super::GuardDepth::enter();
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| paint(frame)));
    match caught {
        Ok(s) => s,
        Err(_) => {
            eprintln!("slooper: internal error painting overlays");
            PaintStats {
                first_diag: Some("internal error painting overlays".into()),
                ..PaintStats::default()
            }
        }
    }
}

/// Row 22 / paint-time degradation bookkeeping: count the drop, keep the
/// FIRST message (the once-per-activation status echo material).
fn note_drop(stats: &mut PaintStats, msg: String) {
    stats.dropped += 1;
    if stats.first_diag.is_none() {
        stats.first_diag = Some(msg);
    }
}

/// v355: test-only panic injector for the PAINT pass — the v302
/// `panic_hook` family (design § 8 item 9). A pin arms it to prove row
/// 22: an injected panic degrades the guarded pass instead of aborting
/// the frame. Production: the empty fn, dead-code eliminated.
#[cfg(not(test))]
fn paint_panic_hook() {}

#[cfg(test)]
fn paint_panic_hook() {
    super::panic_hook::check("overlay paint");
}

/// The pass: L1 surface elements, then L2 canvas elements. NEVER calls
/// request_repaint (v251/v269 laws — the source pin owns that).
pub fn paint(frame: &OverlayFrame) -> PaintStats {
    paint_panic_hook();
    let mut stats = PaintStats::default();
    // --- L1: surface elements (clipped to the anchor surface rect) -------
    for el in &frame.doc.elements {
        if el.layer != Layer::Surface {
            continue;
        }
        paint_element(frame, el, &mut stats);
    }
    // --- L2: canvas elements (Foreground; effective clip minus base ink) ---
    // v358 (ANALOG-2): L2 YIELDS to an open popup/menu — the Foreground
    // canvas paints above popups (the same order), and the Route/SC
    // popups are the authoritative routing editor: a cable must never
    // sit on top of the menu being read.
    // v383: the yield is GEOMETRIC. v358 yielded the WHOLE layer while ANY
    // popup was open (`Popup::is_any_open`) — the Route / SC menus are
    // CloseOnClickOutside (they stay up for multi-toggle), so a pick made
    // in one (or in a combo/menu of an unrelated subwindow) hid EVERY
    // cable, the new one included, until the user dismissed the menu: the
    // "cables don't render until I close the subwindow" report. Now only
    // a cable whose curve (or plug) touches an open popup's area is held
    // back; every other cable — and the pick that was just made — paints
    // on the very next frame.
    stats.popups = open_popup_rects(frame.ctx);
    // v421: floating windows stacked over the mixer occlude the cables the
    // same way a popup does (the Foreground canvas paints ABOVE every
    // `Order::Middle` window, so without this a cable/label showed THROUGH
    // a subwindow). Same geometric yield + drop path as the popups.
    stats.popups.extend(covering_window_rects(frame.ctx, frame.mixer_win));
    stats.labels_open = !frame.vm.dense
        || frame
            .vm
            .edges
            .iter()
            .filter(|e| e.kind != EDGE_KIND_MASTER && edge_is_hot(frame.vm, e.src, e.dst))
            .count()
            <= DENSE_LABEL_MAX_HOT;
    for el in &frame.doc.elements {
        if el.layer != Layer::Canvas {
            continue;
        }
        paint_element(frame, el, &mut stats);
    }
    flush_edge_labels(frame, &mut stats);
    stats
}

/// v383: the area rects of the Foreground popups/menus open this frame
/// (egui keeps ONE open popup per viewport; its Area is a visible
/// Foreground layer — the theme's own L2 layer has no Area state and the
/// tooltip order is separate, so neither lands here).
fn open_popup_rects(ctx: &Context) -> Vec<Rect> {
    // v890: the drag-patch cable chooser is an `open_bool` Popup — NOT
    // memory-tracked, so `is_any_open` stays false while it is up. It is a
    // visible Foreground area like any menu: collect it regardless.
    let any_open = egui::Popup::is_any_open(ctx);
    let l2 = Id::new("slooper-theme-l2");
    let chooser = Id::new("cable_chooser");
    ctx.memory(|m| {
        m.areas()
            .visible_layer_ids()
            .into_iter()
            .filter(|l| l.order == Order::Foreground && l.id != l2)
            .filter(|l| any_open || l.id == chooser)
            .filter_map(|l| m.area_rect(l.id))
            .filter(|r| r.is_finite() && r.width() > 1.0 && r.height() > 1.0)
            .collect()
    })
}

/// v421: the area rects of the visible floating windows (`Order::Middle`)
/// that sit ABOVE the mixer in egui's layer stack. `mixer_win` = the
/// mixer's own window layer id: it and every window below it are skipped
/// (the mixer's own chrome and lower windows cannot occlude the cables the
/// Foreground layer paints over them by design); when the mixer window is
/// not visible (docked / hidden) EVERY visible floating window is above
/// the docked panel and counts. Back-to-front order = `Memory::layer_ids`.
fn covering_window_rects(ctx: &Context, mixer_win: Option<Id>) -> Vec<Rect> {
    ctx.memory(|m| {
        let vis = m.areas().visible_layer_ids();
        let mut out = Vec::new();
        for l in m.layer_ids() {
            if l.order != Order::Middle || !vis.contains(&l) {
                continue;
            }
            if mixer_win == Some(l.id) {
                // Everything collected so far sits BELOW the mixer.
                out.clear();
                continue;
            }
            if let Some(r) = m.area_rect(l.id) {
                if r.is_finite() && r.width() > 1.0 && r.height() > 1.0 {
                    out.push(r);
                }
            }
        }
        out
    })
}

/// v383: slack (px) the popup test grows a popup rect by — a cable that
/// merely grazes a menu's border is held back too (no 1-px overpaint).
const POPUP_YIELD_PAD: f32 = 4.0;

fn hits_popup(popups: &[Rect], r: Rect) -> bool {
    popups.iter().any(|p| p.expand(POPUP_YIELD_PAD).intersects(r))
}

/// v383: does ANY bezier of this canvas iteration (or, for an element
/// without curves, its clip union) touch an open popup? Evaluated ONLY
/// while a popup is open (the common frame pays nothing).
fn iteration_hits_popup(el: &Element, ctx: &BindCtx, union: Rect, popups: &[Rect]) -> bool {
    let mut had_curve = false;
    for prim in &el.prims {
        if let Prim::Bezier { x0, y0, cx0, cy0, cx1, cy1, x1, y1, .. } = prim {
            had_curve = true;
            let ev = |e: &expr::Ex| eval_num(e, ctx).ok().map(|v| v as f32);
            let (Some(a), Some(b), Some(c), Some(d), Some(e), Some(f), Some(g), Some(h)) =
                (ev(x0), ev(y0), ev(cx0), ev(cy0), ev(cx1), ev(cy1), ev(x1), ev(y1))
            else {
                continue;
            };
            let pts = cubic_points(Pos2::new(a, b), Pos2::new(c, d), Pos2::new(e, f), Pos2::new(g, h));
            // Plug radius (8 px halo) at both ends + every chord's bbox.
            let end = |q: Pos2| Rect::from_center_size(q, Vec2::splat(18.0));
            if hits_popup(popups, end(pts[0])) || hits_popup(popups, end(pts[pts.len() - 1])) {
                return true;
            }
            if pts.windows(2).any(|w| hits_popup(popups, Rect::from_two_pos(w[0], w[1]))) {
                return true;
            }
        }
    }
    !had_curve && hits_popup(popups, union)
}

/// v383: paint the queued edge labels. DECLUTTER RULE (stated): labels are
/// placed HOT-FIRST (a cable of the selected / hovered track claims its
/// label before any other), then in element order; a label is dropped
/// when its plate would overlap an already-placed label's plate, would
/// touch an open popup or protected ink, or does not fit wholly inside its clip (a
/// half-visible label reads as garbage). Never moved, never shrunk — a
/// dropped label degrades to the bare (still readable) cable.
fn flush_edge_labels(frame: &OverlayFrame, stats: &mut PaintStats) {
    if stats.pending.is_empty() {
        return;
    }
    let mut pending = std::mem::take(&mut stats.pending);
    pending.sort_by_key(|l| !l.hot); // stable: hot first, then paint order
    let mut placed: Vec<Rect> = Vec::with_capacity(pending.len());
    let mut attempts = 0usize;
    let lid = LayerId::new(Order::Foreground, Id::new("slooper-theme-l2"));
    for l in pending {
        // Pre-layout rejection: the label's own anchor point lies ON its
        // plate (centre / left-middle / top-left corner), so a point inside
        // an already-placed plate (+ gap) PROVES the overlap — drop without
        // paying a text layout (the piled-cable worst case is all drops).
        if placed.iter().any(|q| q.expand(LABEL_GAP).contains(l.pos)) {
            stats.labels_dropped += 1;
            continue;
        }
        // The per-frame label-WORK cap: text layout is the one per-label
        // cost, so only the first LABEL_ATTEMPT_CAP (hot-first) labels are
        // laid out; the rest are dropped like any other overlap (counted).
        // A patch bay past two dozen labels is noise, and the cap keeps the
        // 64-track dense frame inside the budget on the slowest runner.
        if attempts >= LABEL_ATTEMPT_CAP {
            stats.labels_dropped += 1;
            continue;
        }
        attempts += 1;
        let mut p = frame.ctx.layer_painter(lid);
        p.set_clip_rect(l.clip);
        let galley = p.layout_no_wrap(l.content.clone(), egui::FontId::proportional(l.size), l.color);
        let pad = Vec2::new(LABEL_PAD_X, LABEL_PAD_Y);
        let size = galley.size() + pad * 2.0;
        let top_left = match l.align {
            TextAlign::TopLeft => l.pos,
            TextAlign::Center => l.pos - size * 0.5,
            TextAlign::MidLeft => Pos2::new(l.pos.x, l.pos.y - size.y * 0.5),
        };
        let plate = Rect::from_min_size(top_left, size);
        let fits = l.clip.contains_rect(plate);
        if !fits
            || hits_popup(&stats.popups, plate)
            || frame.protected.iter().any(|r| r.intersects(plate))
            || placed.iter().any(|q| q.expand(LABEL_GAP).intersects(plate))
        {
            stats.labels_dropped += 1;
            continue;
        }
        placed.push(plate);
        if let Some(fill) = l.plate {
            p.add(Shape::rect_filled(plate, CornerRadius::same(3), fill));
            if let Some(sc) = l.stroke {
                p.add(Shape::rect_stroke(
                    plate,
                    CornerRadius::same(3),
                    Stroke::new(1.0, sc),
                    egui::StrokeKind::Inside,
                ));
            }
        }
        p.galley(plate.min + pad, galley, l.color);
        stats.labels_drawn += 1;
    }
}

/// v1291: a track label cut with "…" to the surface it is anchored on. The
/// longest default label always fits, so only a user's name is ever cut.
pub(super) fn anchor_label(
    p: &egui::Painter,
    text: &str,
    fid: egui::FontId,
    color: Color32,
    surface_w: f32,
) -> std::sync::Arc<egui::Galley> {
    let longest = format!("Track {}", crate::audio::MAX_LOOPS);
    let floor = p.layout_no_wrap(longest, fid.clone(), color).size().x;
    let mut job = egui::text::LayoutJob::single_section(
        text.to_owned(),
        egui::TextFormat::simple(fid, color),
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width(surface_w.max(floor));
    p.layout_job(job)
}

/// v383: label plate padding (pt) and the minimum gap kept between two
/// placed labels' plates.
const LABEL_PAD_X: f32 = 4.0;
const LABEL_PAD_Y: f32 = 1.0;
const LABEL_GAP: f32 = 2.0;
/// v383: in a DENSE frame (past `CABLE_DENSE_CAP`: hot cables only) labels
/// are drawn only while the hot set is small enough to read — more than
/// this many hot cables is the hairball the fallback exists to avoid, and
/// a label per wire would re-create it (and, priced by the 64-track
/// frame-budget pin, cost the slow Windows runner its headroom).
const DENSE_LABEL_MAX_HOT: usize = 12;
/// v383: labels LAID OUT per frame (hot-first; see `flush_edge_labels`).
const LABEL_ATTEMPT_CAP: usize = 24;

/// v383: is either end of the edge hot (selected / under the pointer)?
/// The ONE definition `$hot` and the label declutter share.
fn edge_is_hot(vm: &OverlayVm, src: u16, dst: u16) -> bool {
    let end_hot = |i: u16| vm.tracks.get(i as usize).is_some_and(|t| t.selected() || t.hover());
    end_hot(src) || end_hot(dst)
}

/// v383: the cable's label text. v1291: each end reads as the popups and
/// badges spell it (the track's short name, else 1-based "T3").
fn edge_label_text(frame: &OverlayFrame, src: u16, dst: u16, kind: u8) -> Option<String> {
    let end = |t: u16| match frame.tags.get(usize::from(t)) {
        Some(tag) => std::borrow::Cow::Borrowed(tag.as_str()),
        None => std::borrow::Cow::Owned(format!("T{}", u32::from(t) + 1)),
    };
    let ends = format!("{} -> {}", end(src), end(dst));
    match kind {
        EDGE_KIND_SC => Some(format!("SC {ends}")),
        EDGE_KIND_ROUTE => Some(ends),
        EDGE_KIND_SLOT => {
            let mut names = frame
                .edge_slots
                .iter()
                .filter(|(s, d, _)| *s == src && *d == dst)
                .map(|(_, _, n)| n.as_str());
            let first = names.next();
            let extra = names.count();
            Some(match first {
                Some(n) => {
                    let n: String = n.chars().take(14).collect();
                    if extra > 0 {
                        format!("{n} +{extra} {ends}")
                    } else {
                        format!("{n} {ends}")
                    }
                }
                None => format!("FX SC {ends}"),
            })
        }
        _ => None,
    }
}

/// v338: one element iteration's bindings — `(edge, track_idx)`: the edge
/// family fills the first slot, the `for: "tracks"` family the second.
type IterBind = (Option<(u16, u16, u8)>, Option<u16>);

fn paint_element(frame: &OverlayFrame, el: &Element, stats: &mut PaintStats) {
    // v338: Per::Tracks joins the iteration families — one iteration per
    // VM track (the per-track decoration family; an anchor's `"=$track"`
    // track binding rides the same index).
    // v910: `Per::Once` borrows a stack slot — no per-element Vec.
    let once: [IterBind; 1] = [(None, None)];
    let owned: Vec<IterBind>;
    let iterations: &[IterBind] = match el.per {
        Per::Once => &once,
        Per::Edges => {
            owned = frame
                .vm
                .edges
                .iter()
                .map(|e| (Some((e.src, e.dst, e.kind)), None))
                .collect();
            &owned
        }
        Per::Cables => {
            owned = frame
                .vm
                .edges
                .iter()
                .filter(|e| e.kind != EDGE_KIND_MASTER || e.dst != EDGE_MASTER)
                .map(|e| (Some((e.src, e.dst, e.kind)), None))
                .collect();
            &owned
        }
        Per::Tracks => {
            owned = (0..frame.vm.tracks.len()).map(|t| (None, Some(t as u16))).collect();
            &owned
        }
    };
    // v358: `clip: "mixer.view"` swaps the clip for the recorded mixer
    // panel rect (a slack loop bulges outside its jack rects).
    let panel_clip = match el.clip {
        None => None,
        Some(ClipTo::MixerView) => {
            let r = frame.geom.mixer_view;
            if r.is_finite() && r.width() > 1.0 && r.height() > 1.0 {
                Some(r)
            } else {
                note_drop(
                    stats,
                    format!("overlay element \"{}\": clip \"mixer.view\" is hidden", el.id),
                );
                return;
            }
        }
    };
    for &(iter, track_idx) in iterations {
        let mut ctx = BindCtx {
            vm: frame.vm,
            iter,
            track_idx,
            anchors: [None, None],
            anchor_k: [1.0, 1.0],
            anchor_kc: [1.0, 1.0],
            anchor_track: None,
            anchor_w: 0.0,
            seam: None,
        };
        // when (visibility)
        if let Some(w) = &el.when {
            match eval_bool(w, &ctx) {
                Ok(true) => {}
                Ok(false) => continue, // hidden by the theme's own condition
                Err(e) => {
                    note_drop(stats, format!("overlay element \"{}\": {e}", el.id));
                    continue;
                }
            }
        }
        // anchors → points + the clip rect
        // anchors are capped at 2 (see BindCtx.anchors): fixed array, no Vec.
        let mut rects_a: [Rect; 2] = [Rect::NOTHING; 2];
        let mut n_rects = 0usize;
        let mut failed = false;
        for (i, a) in el.anchors.iter().enumerate() {
            let track = match &a.track {
                None => None,
                Some(AnchorTrack::Lit(t)) => Some(*t),
                Some(AnchorTrack::Ex(ex)) => match eval_num(ex, &ctx) {
                    Ok(v) if (0.0..=u16::MAX as f64).contains(&v) => Some(v as u16),
                    Ok(_) => {
                        note_drop(
                            stats,
                            format!("overlay element \"{}\": anchor track out of range", el.id),
                        );
                        failed = true;
                        break;
                    }
                    Err(e) => {
                        note_drop(stats, format!("overlay element \"{}\": {e}", el.id));
                        failed = true;
                        break;
                    }
                },
            };
            let Some(r) = anchor_rect(&frame.geom, a, track) else {
                // Row 18: hidden (T2 flag) / scrolled out / absent this
                // frame — the element drops, the warning rides the stats.
                note_drop(
                    stats,
                    format!("overlay element \"{}\": anchor \"{}\" is hidden", el.id, a.surface),
                );
                failed = true;
                break;
            };
            // v383: the anchor's live scale (jack plate growth) scales its
            // authored offset and rides `$a[i].k` for the theme's own math.
            let k = match a.scale_to {
                Some((bw, bh)) => {
                    let kw = if bw > 0.0 { r.width() / bw } else { f32::MAX };
                    let kh = if bh > 0.0 { r.height() / bh } else { f32::MAX };
                    kw.min(kh).clamp(ANCHOR_K_RANGE.0, ANCHOR_K_RANGE.1)
                }
                None => 1.0,
            };
            if let Some(p) = ctx.anchors.get_mut(i) {
                *p = Some(a.point.at(r) + egui::vec2(a.offset.0 * k, a.offset.1 * k));
            }
            if let Some(kk) = ctx.anchor_k.get_mut(i) {
                *kk = k;
            }
            if let Some(kk) = ctx.anchor_kc.get_mut(i) {
                *kk = k.min(ANCHOR_KC_CAP);
            }
            if i == 0 {
                ctx.anchor_track = track;
                ctx.anchor_w = r.width();
            }
            if n_rects < 2 {
                rects_a[n_rects] = r;
                n_rects += 1;
            }
        }
        if failed {
            continue;
        }
        let rects = &rects_a[..n_rects];
        let canvas = el.layer == Layer::Canvas;
        let union = if canvas { rects.iter().fold(rects[0], |u, r| u.union(*r)) } else { rects[0] };
        let clip = panel_clip.unwrap_or(union);
        // v383: the geometric popup yield — see `paint`.
        if canvas && !stats.popups.is_empty() && iteration_hits_popup(el, &ctx, union, &stats.popups) {
            continue;
        }
        // The layer painter: L1 rides the surface's own layer (panel
        // surfaces on Background, window surfaces on Middle — the § 11.2
        // amendment), L2 on Foreground (the dock-ghost precedent).
        let lid = match el.layer {
            Layer::Surface => l1_layer(frame, el.anchors[0].surface, ctx.anchor_track),
            Layer::Canvas => LayerId::new(Order::Foreground, Id::new("slooper-theme-l2")),
        };
        let mut p = frame.ctx.layer_painter(lid);
        p.set_clip_rect(clip);
        let protected = if canvas { frame.protected } else { &[] };
        let mut drew_any = false;
        for prim in &el.prims {
            if paint_prim(frame, prim, &ctx, &p, stats, protected) {
                drew_any = true;
            }
        }
        if drew_any {
            stats.drawn += 1;
        }
    }
}

/// v820: the layer an L1 surface element paints into.
///
/// Window-side surfaces (mixer strips/jack plates, master meter/fader,
/// param rows) used to ride ONE area-less `Order::Middle` layer, which egui
/// draws after EVERY window area — so a floating window stacked over the
/// mixer showed the plates punched through it (v421 fixed only the L2
/// canvas layer). Now such an element paints into its OWNER window's own
/// layer while that window is a visible float: egui's layer stack then
/// occludes it exactly like the window's own widgets (partial overlaps
/// included), and the window's close/collapse/dock simply removes it.
/// While the owner is docked/hidden the surface lives in a panel, so it
/// goes to the `Background` l1 layer — below every floating window.
///
/// v1056 (card t_b0be63af): the mix-page surfaces join the same routing —
/// `mixer.head` (the column-header identity tape) and `mixer.column` (the
/// walnut end cheeks) are the SAME window's surfaces (the column view OF
/// the mixer window). Without them the tape/cheeks rode `Background`
/// under a floated mixer window and never showed (the docked strip tape
/// always did — `mixer.strip` was window_side).
fn l1_layer(frame: &OverlayFrame, surface: &str, track: Option<u16>) -> LayerId {
    let owner = match surface {
        "mixer.strip" | "mixer.strip_jack" | "mixer.column_jack" | "mixer.head" | "mixer.column" => {
            frame.mixer_win
        }
        "master.meter" | "master.fader" => frame.master_win,
        "param.row" => param_row(&frame.geom, track).map(|p| p.win),
        _ => None,
    };
    let window_side = matches!(
        surface,
        "mixer.strip"
            | "mixer.strip_jack"
            | "mixer.column_jack"
            | "mixer.head"
            | "mixer.column"
            | "master.meter"
            | "master.fader"
            | "param.row"
    );
    if window_side {
        if let Some(id) = owner {
            let lid = LayerId::new(Order::Middle, id);
            if frame.ctx.memory(|m| m.areas().visible_layer_ids().contains(&lid)) {
                return lid;
            }
        }
    }
    LayerId::new(Order::Background, Id::new("slooper-theme-l1"))
}

/// The first visible param row of `track`.
fn param_row<'a>(g: &AnchorGeom<'a>, track: Option<u16>) -> Option<&'a VmParam> {
    let ok = |r: &Rect| r.is_finite() && r.width() > 1.0 && r.height() > 1.0;
    g.params.iter().find(|p| Some(p.track) == track && ok(&p.rect))
}

/// The recorded rect of one anchor (None = hidden/absent → row 18).
fn anchor_rect(g: &AnchorGeom, a: &Anchor, track: Option<u16>) -> Option<Rect> {
    let ok = |r: &Rect| r.is_finite() && r.width() > 1.0 && r.height() > 1.0;
    match a.surface {
        "mixer.column" => g.column.get(track? as usize).filter(|r| ok(r)).copied(),
        "mixer.head" => g.head.get(track? as usize).filter(|r| ok(r)).copied(),
        "mixer.fader" => g.fader.get(track? as usize).filter(|r| ok(r)).copied(),
        "mixer.gain" => g.gain.get(track? as usize).filter(|r| ok(r)).copied(),
        "mixer.pan" => g.pan.get(track? as usize).filter(|r| ok(r)).copied(),
        "mixer.strip" => g.strip.get(track? as usize).filter(|r| ok(r)).copied(),
        "mixer.strip_jack" => g.strip_jack.get(track? as usize).filter(|r| ok(r)).copied(),
        "mixer.column_jack" => g.column_jack.get(track? as usize).filter(|r| ok(r)).copied(),
        "master.meter" => ok(&g.master_meter).then_some(g.master_meter),
        "master.fader" => ok(&g.master_fader).then_some(g.master_fader),
        "param.row" => param_row(g, track).map(|p| p.rect),
        _ => None,
    }
}

/// Emit each shape once if its visible bounds miss protected paint. For
/// overlaps, subtract from a single scissor, then reuse the same shape in
/// the disjoint surviving scissors (no re-evaluation or altered geometry).
fn paint_shape(p: &egui::Painter, shape: Shape, protected: &[Rect], clips: &mut Vec<Rect>) -> bool {
    if !protected.is_empty() {
        let visible = p.clip_rect().intersect(shape.visual_bounding_rect().expand(1.0 / p.pixels_per_point()));
        if visible.is_positive() && protected.iter().any(|r| r.intersects(visible)) {
            clips.clear();
            clips.push(visible);
            for protect in protected {
                let len = clips.len();
                for i in (0..len).rev() {
                    let r = clips[i];
                    let hole = r.intersect(*protect);
                    if !hole.is_positive() {
                        continue;
                    }
                    clips.swap_remove(i);
                    clips.extend([
                        r.with_max_y(hole.top()),
                        r.with_min_y(hole.bottom()),
                        r.with_min_y(hole.top()).with_max_y(hole.bottom()).with_max_x(hole.left()),
                        r.with_min_y(hole.top()).with_max_y(hole.bottom()).with_min_x(hole.right()),
                    ].into_iter().filter(Rect::is_positive));
                }
                // Cap draw amplification even for a viewport-sized shape
                // crossing many controls. Drop this shape, never the mask.
                if clips.len() > MAX_PRIMS_PER_ELEMENT || clips.is_empty() {
                    return false;
                }
            }
            if let Some((last, rest)) = clips.split_last() {
                for r in rest {
                    p.with_clip_rect(*r).add(shape.clone());
                }
                p.with_clip_rect(*last).add(shape);
                return true;
            }
            return false;
        }
    }
    p.add(shape);
    true
}

/// Paint one primitive; true when a shape landed. Eval failures degrade
/// the PRIM (skip + count the drop once per element via the caller).
fn paint_prim(
    frame: &OverlayFrame,
    prim: &Prim,
    ctx: &BindCtx,
    p: &egui::Painter,
    stats: &mut PaintStats,
    protected: &[Rect],
) -> bool {
    let n = |ex: &expr::Ex| eval_num(ex, ctx);
    let c = |ex: &expr::Ex| eval_col(ex, ctx).map(expr::to_color32);
    let mut add = |shape| paint_shape(p, shape, protected, &mut stats.canvas_clips);
    match prim {
        Prim::Rect { x, y, w, h, radius, fill, stroke_w, stroke } => {
            // v419: size first (`sel($is_slot, 8*kc, 0.0)` zero-width plugs
            // bail before the position expressions run).
            let (Ok(w), Ok(h)) = (n(w), n(h)) else { return false };
            if !(w > 0.0 && h > 0.0) {
                return false;
            }
            let (Ok(x), Ok(y)) = (n(x), n(y)) else { return false };
            if !x.is_finite() || !y.is_finite() {
                return false;
            }
            let Ok(fill) = c(fill) else { return false };
            let r = Rect::from_min_size(Pos2::new(x as f32, y as f32), Vec2::new(w as f32, h as f32));
            let mut drew = add(Shape::rect_filled(r, CornerRadius::same(radius.clamp(0.0, 127.0) as u8), fill));
            if let Some(s) = stroke {
                if *stroke_w > 0.0 {
                    if let Ok(sc) = c(s) {
                        drew |= add(Shape::rect_stroke(
                            r,
                            CornerRadius::same(radius.clamp(0.0, 127.0) as u8),
                            Stroke::new(*stroke_w, sc),
                            egui::StrokeKind::Inside,
                        ));
                    }
                }
            }
            drew
        }
        Prim::Line { x0, y0, x1, y1, width, color } => {
            let (Ok(a), Ok(b), Ok(cc), Ok(d), Ok(col)) =
                (n(x0), n(y0), n(x1), n(y1), c(color))
            else {
                return false;
            };
            if ![a, b, cc, d].iter().all(|v| v.is_finite()) {
                return false;
            }
            add(Shape::line_segment(
                [Pos2::new(a as f32, b as f32), Pos2::new(cc as f32, d as f32)],
                Stroke::new(*width, col),
            ))
        }
        Prim::Circle { cx, cy, r, fill, stroke_w, stroke } => {
            // v419: the radius is the cheap early-out — the cable theme's
            // `sel($is_sc, r, 0.0)` zero-radius circles (most of every
            // cable's 12 plug prims) bail BEFORE the two centre
            // expressions are evaluated.
            let Ok(rr) = n(r) else { return false };
            if rr <= 0.0 || !rr.is_finite() {
                return false;
            }
            let (Ok(x), Ok(y)) = (n(cx), n(cy)) else { return false };
            if !x.is_finite() || !y.is_finite() {
                return false;
            }
            let center = Pos2::new(x as f32, y as f32);
            let mut drew = false;
            if let Some(f) = fill {
                if let Ok(fc) = c(f) {
                    drew |= add(Shape::circle_filled(center, rr as f32, fc));
                }
            }
            if let Some(s) = stroke {
                if *stroke_w > 0.0 {
                    if let Ok(sc) = c(s) {
                        drew |= add(Shape::circle_stroke(center, rr as f32, Stroke::new(*stroke_w, sc)));
                    }
                }
            }
            drew
        }
        Prim::Arc { cx, cy, r, a0, a1, width, color } => {
            let (Ok(x), Ok(y), Ok(rr), Ok(col)) = (n(cx), n(cy), n(r), c(color)) else { return false };
            if rr <= 0.0 || !rr.is_finite() || !x.is_finite() || !y.is_finite() {
                return false;
            }
            let pts = arc_points(Pos2::new(x as f32, y as f32), rr as f32, *a0, *a1);
            if pts.len() < 2 {
                return false;
            }
            add(Shape::line(pts, Stroke::new(*width, col)))
        }
        Prim::Bezier { x0, y0, cx0, cy0, cx1, cy1, x1, y1, width, color } => {
            // v358: the width is a binding — a failed/non-finite eval
            // drops THIS prim (the finite guard family), the stroke clamps
            // to a sane 0.25..=16 px band. v419: evaluated FIRST so the
            // hot-only halo (width 0 when not hot) skips its 8 coordinate
            // expressions.
            let Ok(wv) = n(width) else { return false };
            if !wv.is_finite() {
                return false;
            }
            if wv <= 0.0 {
                // A width of 0 = "not drawn" (the hot-only halo idiom).
                return false;
            }
            let vals = (n(x0), n(y0), n(cx0), n(cy0), n(cx1), n(cy1), n(x1), n(y1), c(color));
            let (Ok(a), Ok(b), Ok(cx0v), Ok(cy0v), Ok(cx1v), Ok(cy1v), Ok(d), Ok(e), Ok(col)) = vals
            else {
                return false;
            };
            if ![a, b, cx0v, cy0v, cx1v, cy1v, d, e].iter().all(|v| v.is_finite()) {
                return false;
            }
            let wv = wv.clamp(0.25, 16.0) as f32;
            let pts = cubic_points(
                Pos2::new(a as f32, b as f32),
                Pos2::new(cx0v as f32, cy0v as f32),
                Pos2::new(cx1v as f32, cy1v as f32),
                Pos2::new(d as f32, e as f32),
            );
            add(Shape::line(pts, Stroke::new(wv, col)))
        }
        Prim::Polyline { pts, width, color, closed } => {
            let Ok(col) = c(color) else { return false };
            let mut out: Vec<Pos2> = Vec::with_capacity(pts.len() + 1);
            for (px, py) in pts {
                let (Ok(x), Ok(y)) = (n(px), n(py)) else { return false };
                if !x.is_finite() || !y.is_finite() {
                    return false;
                }
                out.push(Pos2::new(x as f32, y as f32));
            }
            if *closed && out.len() >= 2 {
                out.push(out[0]);
            }
            if out.len() < 2 {
                return false;
            }
            add(Shape::line(out, Stroke::new(*width, col)))
        }
        Prim::Text { x, y, source, text, size, color, align, plate, plate_stroke } => {
            // v383: the dense-frame label gate runs BEFORE any expression is
            // evaluated (the x/y midpoint math is the label's whole cost).
            if *source == TextSource::Edge && ctx.iter.is_some() && !stats.labels_open {
                stats.labels_dropped += 1;
                return false;
            }
            let (Ok(px), Ok(py), Ok(col)) = (n(x), n(y), c(color)) else { return false };
            if !px.is_finite() || !py.is_finite() {
                return false;
            }
            // v383: the edge label is QUEUED, not painted — the declutter
            // pass (`flush_edge_labels`) places the whole pass's labels
            // hot-first so no two ever overprint.
            if *source == TextSource::Edge {
                let Some((src, dst, kind)) = ctx.iter else { return false };
                let Some(content) = edge_label_text(frame, src, dst, kind) else { return false };
                let pc = plate.as_ref().and_then(|e| c(e).ok());
                let sc = plate_stroke.as_ref().and_then(|e| c(e).ok());
                stats.pending.push(PendingLabel {
                    content,
                    pos: Pos2::new(px as f32, py as f32),
                    size: *size,
                    color: col,
                    align: *align,
                    plate: pc,
                    stroke: sc,
                    clip: p.clip_rect(),
                    hot: edge_is_hot(frame.vm, src, dst),
                });
                return true;
            }
            let content: &str = match source {
                TextSource::Literal | TextSource::Edge => text.as_str(),
                TextSource::Anchor => {
                    // Paint-time label copy (§ 11.3 label rule): the track
                    // surfaces only in v1; names NEVER enter the VM.
                    let Some(track) = ctx.anchor_track else { return false };
                    let Some(labels) = frame.labels else { return false };
                    match labels.get(track as usize) {
                        Some(s) if !s.trim().is_empty() => s.as_str(),
                        _ => return false,
                    }
                }
            };
            let fid = egui::FontId::proportional(*size);
            let galley = if *source == TextSource::Anchor {
                anchor_label(p, content, fid, col, ctx.anchor_w)
            } else {
                p.layout_no_wrap(content.to_owned(), fid, col)
            };
            // v383: align + plate apply to literal/anchor text too (the
            // default TopLeft / no plate is the v331 paint, byte-equal).
            let origin = Pos2::new(px as f32, py as f32);
            let gs = galley.size();
            let at = match align {
                TextAlign::TopLeft => origin,
                TextAlign::Center => origin - gs * 0.5,
                TextAlign::MidLeft => Pos2::new(origin.x, origin.y - gs.y * 0.5),
            };
            let mut drew = false;
            if let Some(fill) = plate.as_ref().and_then(|e| c(e).ok()) {
                let pr = Rect::from_min_size(at - Vec2::new(LABEL_PAD_X, LABEL_PAD_Y), gs + Vec2::new(LABEL_PAD_X, LABEL_PAD_Y) * 2.0);
                drew |= add(Shape::rect_filled(pr, CornerRadius::same(3), fill));
                if let Some(sc) = plate_stroke.as_ref().and_then(|e| c(e).ok()) {
                    drew |= add(Shape::rect_stroke(pr, CornerRadius::same(3), Stroke::new(1.0, sc), egui::StrokeKind::Inside));
                }
            }
            drew | (!galley.is_empty() && add(Shape::galley(at, galley, col)))
        }
        Prim::Image { x, y, w, h, src, fit } => {
            let (Ok(px), Ok(py), Ok(pw), Ok(ph)) = (n(x), n(y), n(w), n(h)) else { return false };
            if !(pw > 1.0 && ph > 1.0) || !px.is_finite() || !py.is_finite() {
                return false;
            }
            let r = Rect::from_min_size(Pos2::new(px as f32, py as f32), Vec2::new(pw as f32, ph as f32));
            match load_asset(frame.ctx, src) {
                Some(tex) => {
                    let full_uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
                    let mut drew = false;
                    match fit {
                        Fit::Stretch => {
                            drew |= add(Shape::image(tex, r, full_uv, Color32::WHITE));
                        }
                        Fit::Fit => {
                            // Letterbox inside r (the image's own aspect is
                            // unknown here — the cache stores it).
                            if let Some((iw, ih)) = asset_size(src) {
                                let s = (r.width() / iw as f32).min(r.height() / ih as f32);
                                let sz = Vec2::new(iw as f32 * s, ih as f32 * s);
                                let rr = Rect::from_center_size(r.center(), sz);
                                drew |= add(Shape::image(tex, rr, full_uv, Color32::WHITE));
                            }
                        }
                        Fit::Tile => {
                            // Bounded tiling (≤ 64 draws) — a hostile tiny
                            // image must not buy an unbounded draw loop.
                            if let Some((iw, ih)) = asset_size(src) {
                                let mut drawn = 0;
                                let mut yy = r.min.y;
                                while yy < r.max.y && drawn < 64 {
                                    let mut xx = r.min.x;
                                    while xx < r.max.x && drawn < 64 {
                                        let cell = Rect::from_min_size(
                                            Pos2::new(xx, yy),
                                            Vec2::new(iw as f32, ih as f32),
                                        )
                                        .intersect(r);
                                        if cell.width() > 1.0 && cell.height() > 1.0 {
                                            let uv = Rect::from_min_max(
                                                Pos2::ZERO,
                                                Pos2::new(
                                                    (cell.width() / iw as f32).min(1.0),
                                                    (cell.height() / ih as f32).min(1.0),
                                                ),
                                            );
                                            drew |= add(Shape::image(tex, cell, uv, Color32::WHITE));
                                            drawn += 1;
                                        }
                                        xx += iw as f32;
                                    }
                                    yy += ih as f32;
                                }
                            }
                        }
                    }
                    drew
                }
                None => {
                    // Row 20: decode failure / missing / oversize → flat
                    // fill + diagnostic (never a silent hole).
                    add(Shape::rect_filled(r, CornerRadius::ZERO, Color32::DARK_GRAY));
                    note_drop(stats, format!("overlay image \"{src}\": decode failed — flat fill"));
                    false
                }
            }
        }
    }
}

fn arc_points(c: Pos2, r: f32, a0: f32, a1: f32) -> Vec<Pos2> {
    let steps = ((a1 - a0).abs() / 360.0 * CURVE_SUBDIV as f32 * 4.0).ceil() as usize;
    let steps = steps.clamp(2, 128);
    (0..=steps)
        .map(|i| {
            let a = (a0 + (a1 - a0) * i as f32 / steps as f32).to_radians();
            Pos2::new(c.x + a.cos() * r, c.y + a.sin() * r)
        })
        .collect()
}

/// v383: the bezier's step count from its OWN control polygon. A cubic's
/// chord error over n uniform steps is <= (1/8) * max|B''| / n^2 with
/// |B''| <= 6 * max(|P0-2P1+P2|, |P1-2P2+P3|); solving for the tolerance
/// gives n. Short/flat curves keep the [`CURVE_SUBDIV`] floor (so a
/// fader-scale curve costs exactly what it did), long/slack ones grow to
/// the [`CURVE_SUBDIV_MAX`] ceiling. Non-finite input degrades to the
/// floor (the finite guards upstream already drop those prims).
fn cubic_steps(a: Pos2, c0: Pos2, c1: Pos2, b: Pos2) -> usize {
    let d0 = (a.to_vec2() - c0.to_vec2() * 2.0 + c1.to_vec2()).length();
    let d1 = (c0.to_vec2() - c1.to_vec2() * 2.0 + b.to_vec2()).length();
    let m = d0.max(d1);
    if !m.is_finite() {
        return CURVE_SUBDIV;
    }
    let n = (0.75 * m / CURVE_FLAT_TOL_PX).sqrt().ceil();
    (n as usize).clamp(CURVE_SUBDIV, CURVE_SUBDIV_MAX)
}

/// The cubic's tessellated polyline (v383: [`cubic_steps`] adaptive steps,
/// was a flat [`CURVE_SUBDIV`] — the spike's cable path, § 11.9).
pub(crate) fn cubic_points(a: Pos2, c0: Pos2, c1: Pos2, b: Pos2) -> Vec<Pos2> {
    let steps = cubic_steps(a, c0, c1, b);
    (0..=steps)
        .map(|i| {
            let t = i as f32 / steps as f32;
            let u = 1.0 - t;
            Pos2::new(
                u * u * u * a.x + 3.0 * u * u * t * c0.x + 3.0 * u * t * t * c1.x + t * t * t * b.x,
                u * u * u * a.y + 3.0 * u * u * t * c0.y + 3.0 * u * t * t * c1.y + t * t * t * b.y,
            )
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Assets (§ 11.5): PNG-only, theme-scoped folder, capped reads, decode
// failure → flat fill (row 20). The cache is per (theme id, name).
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct AssetEntry {
    tex: Option<egui::TextureId>,
    /// The OWNING handle (v960): egui frees a texture when its last
    /// `TextureHandle` drops, so the cache must hold one for as long as it
    /// serves the bare `tex` id — a handle left local to `decode_asset`
    /// freed the image the frame it was uploaded (painted once, then
    /// "Failed to find texture" forever). Handles are Clone/retain-counted.
    #[allow(dead_code)] // RAII only: dropping it frees the texture
    keep: Option<egui::TextureHandle>,
    size: (u32, u32),
    bytes: u64,
    /// v1014 (card t_6006be3b): the file's (mtime_ns, len) at the last
    /// stat; `(0, 0)` = absent then. Hot reload edits PNGs on disk while
    /// the 1 Hz poll only stats the `.theme.jsonc`, so an entry is only
    /// valid while its stamp matches a fresh stat — otherwise the image
    /// (and a cached MISS) would never refresh without a restart.
    stamp: (u64, u64),
}

thread_local! {
    static ASSETS: RwLock<HashMap<(String, String), AssetEntry>> =
        RwLock::new(HashMap::new());
    /// Per-theme decoded-byte budget (§ 11.5: ≤ 4 MiB TOTAL PER THEME,
    /// charged as w*h*4 RGBA bytes per image since v1019 — the compressed
    /// file length never counts against it).
    /// v1014: credit is RECLAIMED when a stamped entry re-decodes, so a
    /// re-saved image cannot stack on the old texture's bytes.
    static ASSET_BUDGETS: RwLock<HashMap<String, u64>> = RwLock::new(HashMap::new());
}

/// The file's (mtime_ns, len) identity, `(0, 0)` when absent/not a file.
/// Nanos (not `stamp_of`'s whole seconds): a same-length save inside one
/// second must still be seen.
fn asset_stamp(path: &std::path::Path) -> (u64, u64) {
    std::fs::metadata(path)
        .ok()
        .filter(|m| m.is_file())
        .map(|m| {
            let mt = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_nanos() as u64)
                .unwrap_or(0);
            (mt, m.len())
        })
        .unwrap_or((0, 0))
}

/// v1014: reclaim a stale entry's budget credit BEFORE re-decode (the map
/// never shrinks on its own otherwise — a repeatedly-edited theme would
/// eventually hit the 4 MiB cap with live textures long gone).
fn reclaim_asset_budget(theme: &str, bytes: u64) {
    if bytes == 0 {
        return;
    }
    ASSET_BUDGETS.with(|b| {
        let mut b = b.write().unwrap_or_else(|p| p.into_inner());
        if let Some(used) = b.get_mut(theme) {
            *used = used.saturating_sub(bytes);
        }
    });
}

/// Test-only view of a theme's decoded-byte budget (v1014 pin: the credit
/// is reclaimed on re-decode, never stacked).
#[cfg(test)]
pub(super) fn asset_budget_for_test(theme: &str) -> u64 {
    ASSET_BUDGETS
        .with(|b| b.read().ok().and_then(|m| m.get(theme).copied()))
        .unwrap_or(0)
}

/// The active theme's asset, decoded + uploaded once per file stamp
/// (None = missing / oversize / decode failure — the caller flat-fills,
/// row 20). v1014: every call re-stats the file; an unchanged stamp serves
/// the cache, a changed one (edit / add / delete) re-decodes.
pub(super) fn load_asset(ctx: &Context, name: &str) -> Option<egui::TextureId> {
    let theme = crate::theme::active_id()?;
    // Defense in depth: the resolver validated the name; re-check before
    // ANY path touches the fs (chained single-component joins — W14 law).
    if !valid_image_name(name) {
        return None;
    }
    let dir = crate::theme::default_dir().join(&theme).join(name);
    let stamp = asset_stamp(&dir);
    let cached = ASSETS
        .with(|a| a.read().ok()?.get(&(theme.clone(), name.to_string())).cloned());
    if let Some(e) = &cached {
        if e.stamp == stamp {
            return e.tex;
        }
        // Stale (edited / deleted / replaced): the old entry's credit goes
        // back before the re-decode below.
        reclaim_asset_budget(&theme, e.bytes);
    }
    let mut entry = if stamp.1 > 0 && stamp.1 <= MAX_IMAGE_BYTES {
        match std::fs::File::open(&dir) {
            Ok(mut f) => {
                use std::io::Read;
                let mut buf: Vec<u8> = Vec::new();
                if f.by_ref().take(MAX_IMAGE_BYTES + 1).read_to_end(&mut buf).is_ok()
                    && buf.len() as u64 <= MAX_IMAGE_BYTES
                {
                    decode_asset(ctx, &theme, name, &buf)
                } else {
                    AssetEntry { tex: None, keep: None, size: (0, 0), bytes: 0, stamp: (0, 0) }
                }
            }
            Err(_) => AssetEntry { tex: None, keep: None, size: (0, 0), bytes: 0, stamp: (0, 0) },
        }
    } else {
        // Absent, or oversize (row 20): cached MISS — now stamp-keyed, so a
        // later add/edit is seen again (v1014).
        AssetEntry { tex: None, keep: None, size: (0, 0), bytes: 0, stamp: (0, 0) }
    };
    entry.stamp = stamp;
    if entry.tex.is_some() {
        ASSET_BUDGETS.with(|b| {
            let mut b = b.write().unwrap_or_else(|p| p.into_inner());
            *b.entry(theme.clone()).or_insert(0) += entry.bytes;
        });
    }
    ASSETS.with(|a| {
        let mut a = a.write().unwrap_or_else(|p| p.into_inner());
        a.insert((theme, name.to_string()), entry.clone());
    });
    entry.tex
}

fn decode_asset(ctx: &Context, theme: &str, name: &str, buf: &[u8]) -> AssetEntry {
    let reader = image::ImageReader::new(std::io::Cursor::new(buf)).with_guessed_format();
    let Ok(reader) = reader else {
        return AssetEntry { tex: None, keep: None, size: (0, 0), bytes: 0, stamp: (0, 0) };
    };
    // PNG only (§ 11.5); dimensions capped BEFORE the decode work.
    if !matches!(reader.format(), Some(image::ImageFormat::Png)) {
        return AssetEntry { tex: None, keep: None, size: (0, 0), bytes: 0, stamp: (0, 0) };
    }
    let Ok((w, h)) = reader.into_dimensions() else {
        return AssetEntry { tex: None, keep: None, size: (0, 0), bytes: 0, stamp: (0, 0) };
    };
    if w == 0 || h == 0 || w > MAX_IMAGE_PX || h > MAX_IMAGE_PX {
        return AssetEntry { tex: None, keep: None, size: (0, 0), bytes: 0, stamp: (0, 0) };
    }
    // The combined per-theme budget (row 20 shape on overflow). v1019
    // (card t_547c0839): the budget charges DECODED RGBA bytes (w*h*4 —
    // known here, BEFORE the decode work), never the compressed FILE
    // length: a flat 2048x2048 PNG compresses ~1000:1, so file-byte
    // accounting admitted 48 of them under the documented 4 MiB cap =
    // 768 MiB of RGBA + ~0.7 s of GUI-thread decode. Dims are capped at
    // MAX_IMAGE_PX above, so the u64 product cannot overflow.
    let decoded = w as u64 * h as u64 * 4;
    let used = ASSET_BUDGETS
        .with(|b| b.read().ok()?.get(theme).copied())
        .unwrap_or(0);
    if used + decoded > MAX_THEME_IMAGE_BYTES {
        return AssetEntry { tex: None, keep: None, size: (0, 0), bytes: 0, stamp: (0, 0) };
    }
    let Ok(img) = image::load_from_memory_with_format(buf, image::ImageFormat::Png) else {
        return AssetEntry { tex: None, keep: None, size: (0, 0), bytes: 0, stamp: (0, 0) };
    };
    let rgba = img.to_rgba8();
    let color = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], rgba.as_raw());
    // The texture name is THEME-scoped: two themes may carry different
    // images under the same asset name.
    let handle = ctx.load_texture(
        format!("slooper-theme-{theme}-{name}"),
        color,
        egui::TextureOptions::LINEAR,
    );
    AssetEntry {
        tex: Some(handle.id()),
        keep: Some(handle),
        size: (w, h),
        // v1019: the DECODED bytes charged above — the reclaim path
        // subtracts this same unit, so charge and record must match.
        bytes: decoded,
        // v1014: the caller stamps this with the file's (mtime_ns, len).
        stamp: (0, 0),
    }
}

fn asset_size(name: &str) -> Option<(u32, u32)> {
    let theme = crate::theme::active_id()?;
    ASSETS
        .with(|a| a.read().ok()?.get(&(theme, name.to_string())).map(|e| e.size))
        .filter(|s| s.0 > 0 && s.1 > 0)
}

// ---------------------------------------------------------------------------
// Skin seams (L0, § 11.4) — the law-6 renderers consult these at their own
// paint seam. Paint-only: the seam allocates NO response; the base widget
// keeps hit-test, ranges, hover text, keyboard and value computation.
// ---------------------------------------------------------------------------

/// v388 (ANALOG-S1, defect D1): the HOST surface a skin paints into — the
/// calling `Ui`'s own layer + clip rect. A skin is a paint-order citizen of
/// its host: it lands in the host's layer right after the base widget
/// (z-order = paint order, so a floating window above the host covers it)
/// and is clipped to `rect ∩ host.clip` (a strip scrolled/clipped out of
/// its panel paints nothing outside the panel). No global skin layer.
#[derive(Clone, Copy, Debug)]
pub struct SkinHost {
    pub layer: LayerId,
    pub clip: Rect,
}

/// Paint the active skin for `kind` over `rect` (clipped to `rect ∩
/// host.clip`). `vars` carries the seam context ($norm / $mute / …);
/// `vertical` orients the cap; `host` is the calling Ui's layer + clip
/// (see [`SkinHost`]). Returns true when a skin painted.
pub fn skin_paint(
    ctx: &Context,
    kind: &str,
    rect: Rect,
    vertical: bool,
    vars: &SeamVars,
    host: SkinHost,
) -> bool {
    let Some(doc) = crate::theme::active_skins() else { return false };
    let Some(skin) = doc.get(kind) else { return false };
    // v392 (ANALOG-S3): a skin whose rect lies wholly outside its host's
    // clip (a strip scrolled out of the mixer) has no visible pixel — skip
    // every expression/shape. "A skin painted" stays true: the base widget
    // has a skin; the callers' label re-paint is clipped by the same host
    // clip. This is what keeps 64 strips x 6 controls x 12 prims inside the
    // frame budget: only the on-screen controls evaluate.
    let vis = rect.intersect(host.clip);
    if !(vis.width() > 0.0 && vis.height() > 0.0) {
        return true;
    }
    let empty = OverlayVm::default();
    // v390: `$rect.*` is the skin's own widget rect (pre-clip, absolute).
    let mut sv = *vars;
    sv.rect = [rect.min.x, rect.min.y, rect.width(), rect.height()];
    let ctxb = BindCtx {
        vm: &empty,
        iter: None,
        track_idx: None,
        anchors: [None, None],
        anchor_k: [1.0, 1.0],
        anchor_kc: [1.0, 1.0],
        anchor_track: None,
        anchor_w: 0.0,
        seam: Some(sv),
    };
    let mut p = ctx.layer_painter(host.layer);
    p.set_clip_rect(vis);
    // chrome
    if let Some(chrome) = &skin.chrome {
        match chrome {
            Chrome::Vector { fill, stroke, width, radius } => {
                if let Ok(fc) = eval_col(fill, &ctxb) {
                    p.add(Shape::rect_filled(
                        rect,
                        CornerRadius::same((*radius).clamp(0.0, 32.0) as u8),
                        expr::to_color32(fc),
                    ));
                }
                if let (Some(s), true) = (stroke, *width > 0.0) {
                    if let Ok(sc) = eval_col(s, &ctxb) {
                        p.add(Shape::rect_stroke(
                            rect,
                            CornerRadius::same((*radius).clamp(0.0, 32.0) as u8),
                            Stroke::new(*width, expr::to_color32(sc)),
                            egui::StrokeKind::Inside,
                        ));
                    }
                }
            }
            Chrome::Image { src, fit } => {
                if let Some(tex) = load_asset(ctx, src) {
                    let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
                    match fit {
                        Fit::Stretch => {
                            p.image(tex, rect, uv, Color32::WHITE);
                        }
                        Fit::Fit => {
                            if let Some((iw, ih)) = asset_size(src) {
                                let s = (rect.width() / iw as f32).min(rect.height() / ih as f32);
                                let rr = Rect::from_center_size(rect.center(), Vec2::new(iw as f32 * s, ih as f32 * s));
                                p.image(tex, rr, uv, Color32::WHITE);
                            }
                        }
                        Fit::Tile => {
                            if let Some((iw, ih)) = asset_size(src) {
                                let mut drawn = 0;
                                let mut yy = rect.min.y;
                                while yy < rect.max.y && drawn < 64 {
                                    let mut xx = rect.min.x;
                                    while xx < rect.max.x && drawn < 64 {
                                        let cell = Rect::from_min_size(
                                            Pos2::new(xx, yy),
                                            Vec2::new(iw as f32, ih as f32),
                                        )
                                        .intersect(rect);
                                        if cell.width() > 1.0 && cell.height() > 1.0 {
                                            p.image(tex, cell, uv, Color32::WHITE);
                                            drawn += 1;
                                        }
                                        xx += iw as f32;
                                    }
                                    yy += ih as f32;
                                }
                            }
                        }
                    }
                } else {
                    // Row 20: flat fill, never a silent hole.
                    p.add(Shape::rect_filled(rect, CornerRadius::ZERO, Color32::DARK_GRAY));
                }
            }
        }
    }
    // v392 (ANALOG-S3): the skin's primitive list — the overlay grammar,
    // painted through the SAME `paint_prim` (a minimal empty frame: skins
    // carry no view-model, no cables, no anchor labels).
    if !skin.paint.is_empty() {
        let geom = AnchorGeom {
            column: &[],
            head: &[],
            fader: &[],
            gain: &[],
            pan: &[],
            strip: &[],
            strip_jack: &[],
            column_jack: &[],
            mixer_view: Rect::NOTHING,
            master_meter: Rect::NOTHING,
            master_fader: Rect::NOTHING,
            params: &[],
        };
        let none = OverlayDoc { elements: Vec::new(), needs_vm: false };
        let frame = OverlayFrame {
            ctx,
            doc: &none,
            vm: &empty,
            geom,
            labels: None,
            tags: &[],
            protected: &[],
            edge_slots: &[],
            mixer_win: None, master_win: None,
        };
        let mut stats = PaintStats::default();
        for prim in &skin.paint {
            paint_prim(&frame, prim, &ctxb, &p, &mut stats, &[]);
        }
    }
    // indicator — from the SAME normalized value the base widget uses.
    if let Some(ind) = skin.indicator {
        let norm = vars.norm.clamp(0.0, 1.0);
        let accent = crate::kit::active_palette().accent;
        match ind {
            Indicator::Cap => {
                let cap = if vertical {
                    let h = (rect.height() - 8.0).max(2.0);
                    let y = rect.max.y - 4.0 - norm * h;
                    Rect::from_center_size(
                        Pos2::new(rect.center().x, y),
                        Vec2::new((rect.width() * 0.8).max(6.0), 7.0),
                    )
                } else {
                    let w = (rect.width() - 8.0).max(2.0);
                    let x = rect.min.x + 4.0 + norm * w;
                    Rect::from_center_size(
                        Pos2::new(x, rect.center().y),
                        Vec2::new(7.0, (rect.height() * 0.8).max(6.0)),
                    )
                };
                p.add(Shape::rect_filled(cap, CornerRadius::same(2), accent));
            }
            Indicator::Pointer => {
                // Knob pointer: a 270° sweep from 7:30 to 4:30 (the
                // console idiom); the angle is the engine's, from the
                // base widget's own normalized value.
                let a = (-135.0 + norm * 270.0).to_radians();
                let c = rect.center();
                let r = rect.width().min(rect.height()) * 0.38;
                let tip = Pos2::new(c.x + a.sin() * r, c.y - a.cos() * r);
                p.add(Shape::line_segment([c, tip], Stroke::new(2.0, accent)));
            }
        }
    }
    true
}

/// Re-paint a widget's in-rect label over a painted skin, centered (the
/// § 11.2 L0 intent — text is never covered by the skin's chrome).
pub fn skin_text(ctx: &Context, host: SkinHost, rect: Rect, text: &str, size: f32, color: Color32) {
    if text.trim().is_empty() {
        return;
    }
    let mut p = ctx.layer_painter(host.layer);
    p.set_clip_rect(host.clip);
    let fid = egui::FontId::proportional(size);
    let galley = p.layout_no_wrap(text.to_owned(), fid, color);
    let pos = Pos2::new(rect.center().x - galley.size().x / 2.0, rect.center().y - galley.size().y / 2.0);
    p.galley(pos, galley, color);
}