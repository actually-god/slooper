//! The token + surface tables (docs/THEMING-DESIGN.md § 3.1 / § 3.2): the
//! SINGLE source for which keys a theme may set, their value kinds, their
//! clamps and their contrast-floor pairs. The resolver, `theme::apply`, the
//! MCP choices and the docs all read these tables, and a pin proves every
//! row appears in `themes/theme_schema.jsonc` (docs cannot drift).

/// Where a value lands once resolved.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    /// `#rgb|#rrggbb|#rrggbbaa` or an expression evaluating to a color.
    Color,
    /// A number; the bounds are INCLUSIVE. An out-of-range value is a token
    /// rejection, never a silent clamp (design § 3.1).
    Num(&'static str, f64, f64),
    /// A two-element array of numbers, or expressions evaluating to them.
    Vec2(&'static str, f64, f64),
    Bool,
    /// A fixed string set.
    Enum(&'static [&'static str]),
}

/// One themable token.
#[derive(Clone, Copy, Debug)]
pub struct Token {
    /// The full dotted key, e.g. `chrome.accent`, `visuals.panel_fill`.
    pub key: &'static str,
    pub kind: Kind,
    /// The `kit::` const or egui field this maps to (doc/audit text).
    pub maps: &'static str,
}

/// T1 tokens (design § 3.1). Order is stable; new rows are additive
/// (ABI-minor) and must never shrink the table.
pub const TOKENS: &[Token] = &[
    // —— chrome.* (kit::Palette) ——————————————————————————————
    Token { key: "chrome.accent", kind: Kind::Color, maps: "kit::ACCENT (+ Kit.accent)" },
    Token { key: "chrome.text", kind: Kind::Color, maps: "kit::TEXT, noninteractive fg_stroke" },
    Token { key: "chrome.muted", kind: Kind::Color, maps: "kit::MUTED, weak_text_color" },
    Token { key: "chrome.danger", kind: Kind::Color, maps: "kit::DANGER" },
    Token { key: "chrome.destroy", kind: Kind::Color, maps: "kit::DESTROY" },
    Token { key: "chrome.warn", kind: Kind::Color, maps: "kit::WARN" },
    Token { key: "chrome.rec_on", kind: Kind::Color, maps: "kit::REC_ON" },
    Token { key: "chrome.auto", kind: Kind::Color, maps: "kit::AUTO" },
    Token { key: "chrome.caption", kind: Kind::Color, maps: "kit::CAPTION" },
    Token { key: "chrome.readout", kind: Kind::Color, maps: "kit::READOUT" },
    Token { key: "chrome.sep", kind: Kind::Color, maps: "kit::SEP (decorative, exempt)" },
    Token { key: "chrome.sep_soft", kind: Kind::Color, maps: "kit::SEP_SOFT (decorative, exempt)" },
    Token { key: "chrome.edge", kind: Kind::Color, maps: "kit::EDGE (decorative, exempt)" },
    Token { key: "chrome.sb_track", kind: Kind::Color, maps: "kit::SB_TRACK" },
    Token { key: "chrome.sb_thumb", kind: Kind::Color, maps: "kit::SB_THUMB" },
    Token { key: "chrome.sb_thumb_hi", kind: Kind::Color, maps: "kit::SB_THUMB_HI" },
    Token { key: "chrome.knob_fill", kind: Kind::Color, maps: "Kit.knob_fill" },
    Token { key: "chrome.knob_fill_hover", kind: Kind::Color, maps: "Kit.knob_fill_hover" },
    Token { key: "chrome.knob_ring", kind: Kind::Color, maps: "Kit.ring" },
    Token { key: "chrome.knob_ring_hover", kind: Kind::Color, maps: "Kit.ring_hover" },
    // —— data.* (kit::Palette — v390, analog-overhaul S6) ——————————————
    // The MASTER OUT spectrum + meter TONES. Geometry / mappings / band
    // thresholds stay engine-owned; the resolver enforces § 3.2 (3:1 floors,
    // luminance-monotone ramp, trace != hold).
    Token { key: "data.spec_bed", kind: Kind::Color, maps: "kit::SPEC_BG (spectrum bed)" },
    Token { key: "data.spec_grid", kind: Kind::Color, maps: "kit::SPEC_GRID (decorative, exempt)" },
    Token { key: "data.spec_txt", kind: Kind::Color, maps: "kit::SPEC_TXT (axis text)" },
    Token { key: "data.spec_lo", kind: Kind::Color, maps: "kit::SPEC_RAMP_LO (ramp, quiet)" },
    Token { key: "data.spec_mid", kind: Kind::Color, maps: "kit::SPEC_RAMP_MID (ramp)" },
    Token { key: "data.spec_hi", kind: Kind::Color, maps: "kit::SPEC_RAMP_HI (ramp, loud)" },
    Token { key: "data.spec_trace", kind: Kind::Color, maps: "kit::SPEC_TRACE (peak caps / cursor)" },
    Token { key: "data.spec_hold", kind: Kind::Color, maps: "kit::SPEC_PK_HOLD (keep-peaks hold trace)" },
    Token { key: "data.meter_bed", kind: Kind::Color, maps: "kit::METER_BG (decorative, exempt)" },
    Token { key: "data.meter_track", kind: Kind::Color, maps: "kit::METER_TRACK (L/R letters + track, exempt)" },
    Token { key: "data.meter_ok", kind: Kind::Color, maps: "kit::METER_GREEN (band below -12 dB)" },
    Token { key: "data.meter_warn", kind: Kind::Color, maps: "kit::METER_YELLOW (band -12..-3 dB)" },
    Token { key: "data.meter_hot", kind: Kind::Color, maps: "kit::METER_HOT (band above -3 dB)" },
    Token { key: "data.meter_hold", kind: Kind::Color, maps: "kit::METER_HOLD (dB scale ticks + numbers)" },
    Token { key: "data.meter_peak", kind: Kind::Color, maps: "kit::METER_PEAK (peak-hold line)" },
    // —— visuals.* (egui Visuals) ——————————————————————————————
    Token { key: "visuals.panel_fill", kind: Kind::Color, maps: "Visuals.panel_fill" },
    Token { key: "visuals.window_fill", kind: Kind::Color, maps: "Visuals.window_fill" },
    Token { key: "visuals.faint_bg", kind: Kind::Color, maps: "Visuals.faint_bg_color" },
    Token { key: "visuals.extreme_bg", kind: Kind::Color, maps: "Visuals.extreme_bg_color" },
    Token { key: "visuals.selection_bg", kind: Kind::Color, maps: "Visuals.selection.bg_fill" },
    Token { key: "visuals.selection_stroke", kind: Kind::Color, maps: "Visuals.selection.stroke.color" },
    Token { key: "visuals.widget_inactive_bg", kind: Kind::Color, maps: "widgets.inactive bg_fill" },
    Token { key: "visuals.widget_hover_bg", kind: Kind::Color, maps: "widgets.hovered bg_fill" },
    Token { key: "visuals.widget_active_bg", kind: Kind::Color, maps: "widgets.active bg_fill" },
    Token {
        key: "visuals.widget_stroke",
        kind: Kind::Num("px", 0.0, 2.5),
        maps: "widgets.*.bg_stroke.width",
    },
    Token { key: "visuals.button_frame", kind: Kind::Bool, maps: "Visuals.button_frame" },
    Token { key: "visuals.striped", kind: Kind::Bool, maps: "Visuals.striped" },
    Token { key: "visuals.window_stroke", kind: Kind::Color, maps: "Visuals.window_stroke.color" },
    // v307 (THEME-4, ABI-minor additive): the egui separator / noninteractive
    // outline colour — every `ui.separator()` in the app. Decorative hairline,
    // exempt from the contrast floor exactly like chrome.sep (design § 3.1).
    Token { key: "visuals.separator", kind: Kind::Color, maps: "widgets.noninteractive.bg_stroke.color (ui.separator)" },
    Token {
        key: "visuals.window_corner_radius",
        kind: Kind::Num("px", 0.0, 12.0),
        maps: "Visuals.window_corner_radius",
    },
    Token {
        key: "visuals.menu_corner_radius",
        kind: Kind::Num("px", 0.0, 12.0),
        maps: "Visuals.menu_corner_radius",
    },
    Token {
        key: "visuals.widget_corner_radius",
        kind: Kind::Num("px", 0.0, 12.0),
        maps: "Visuals.widgets.*.corner_radius",
    },
    // —— spacing.* (egui Style.spacing) —————————————————————————
    // v304 (THEME-3 wire): FINAL clamp numbers — the layout-extremes pin
    // (design § 6 Wire item 5) owns them. The stacked-max envelope is bounded
    // by the v30 mixer-alignment law (|grid−mixer| < 6.0 at 1440 px): the
    // probe measured sp[4]/pad[3]/text1.05 = 4.5 px drift (margin 1.5) and
    // the initial sp12/pad10/text1.15 = 12.1 px (RED). Out-of-range is a
    // token rejection, never a clamp (§ 3.1).
    Token {
        key: "spacing.item_spacing",
        kind: Kind::Vec2("px", 2.0, 4.0),
        maps: "Style.spacing.item_spacing",
    },
    Token {
        key: "spacing.button_padding",
        kind: Kind::Vec2("px", 2.0, 3.0),
        maps: "Style.spacing.button_padding",
    },
    Token {
        key: "spacing.window_margin",
        kind: Kind::Num("px", 0.0, 12.0),
        maps: "Style.spacing.window_margin",
    },
    Token {
        key: "spacing.menu_margin",
        kind: Kind::Num("px", 0.0, 12.0),
        maps: "Style.spacing.menu_margin",
    },
    Token { key: "spacing.indent", kind: Kind::Num("px", 0.0, 24.0), maps: "Style.spacing.indent" },
    // —— text.* / animation ————————————————————————————————————
    Token {
        key: "text.scale",
        kind: Kind::Num("x", 0.9, 1.05),
        maps: "Style.text_styles sizes × k",
    },
    Token {
        key: "text.mono_scale",
        kind: Kind::Num("x", 0.9, 1.05),
        maps: "Style.text_styles[Monospace] size × k",
    },
    Token { key: "animation_time", kind: Kind::Num("s", 0.0, 0.5), maps: "Style.animation_time" },
    // v327 (card t_ef7c20a4, ABI-minor additive): the ONE themable layout
    // flag — the FIXED-INTERACTABLES opt-in. false (default: built-in AND
    // bundled minimal) keeps every mixer control a constant size at a
    // constant position while a track/dock/page resizes (only the blank
    // flexes); true restores the pre-v327 proportional law (rows, faders
    // and slider widths scale with their container).
    Token {
        key: "layout.scale_interactables",
        kind: Kind::Bool,
        maps: "v327 fixed-interactables law (ui.rs mixer_strip / mix_column / level_row / fx_buttons)",
    },
    // v330 (card t_61687f01, ABI-minor additive): the ONE themable track-tint
    // scalar — an EXPLICIT base-wash alpha for a colored track's whole-track
    // tint (lane / strip / head plate all wear it; the head plate stacks it
    // on the wash). ABSENT (built-in + every pre-v330 theme): the built-in
    // per-(base, surface) constants in ui.rs rule. The bundled minimal theme
    // supplies a quieter value — the theme FILE carries its look (the v307
    // law: no theme-id branch in painter code). Out of range = resolve-time
    // warning + fallback to the built-in constants (§ 3.1 reject-never-clamp).
    Token {
        key: "tint.track_alpha",
        kind: Kind::Num("x", 0.0, 0.30),
        maps: "v330 track tint (ui.rs track_tint)",
    },
];

pub fn token(key: &str) -> Option<&'static Token> {
    TOKENS.iter().find(|t| t.key == key)
}

/// A T2 surface (design § 3.2). `protect` = the app refuses `false` here
/// and says so (never silently).
#[derive(Clone, Copy, Debug)]
pub struct Surface {
    pub key: &'static str,
    pub kind: Kind,
    pub protect: bool,
}

/// T2 surfaces. Order is stable; new rows ship with reachability notes
/// (THEME-3's pins check the "still reachable via" column against real UI).
pub const SURFACES: &[Surface] = &[
    Surface {
        key: "topbar.tier",
        kind: Kind::Enum(&["auto", "fold", "compact"]),
        protect: false,
    },
    Surface { key: "topbar.version_row", kind: Kind::Bool, protect: false },
    Surface { key: "topbar.applied_label", kind: Kind::Bool, protect: false },
    // v307 (THEME-4, ABI-minor additive): four more FOLDABLE surfaces so a
    // theme can declutter the arrangement toolbar, the mixer strip, the piano
    // roll and the plugin editor. Each hides purely informational chrome whose
    // function stays reachable elsewhere (the pins name where).
    Surface { key: "hints.inline", kind: Kind::Bool, protect: false },
    Surface { key: "mixer.strip_readout", kind: Kind::Bool, protect: false },
    Surface { key: "roll.zoom_buttons", kind: Kind::Bool, protect: false },
    Surface { key: "fx.preset_label", kind: Kind::Bool, protect: false },
    Surface { key: "topbar.xruns", kind: Kind::Bool, protect: true },
    Surface { key: "topbar.status", kind: Kind::Bool, protect: true },
    Surface { key: "topbar.transport", kind: Kind::Bool, protect: true },
    Surface { key: "topbar.auto_miss", kind: Kind::Bool, protect: true },
    Surface { key: "mixer.rows", kind: Kind::Bool, protect: true },
    Surface { key: "mixer.master", kind: Kind::Bool, protect: true },
];

pub fn surface(key: &str) -> Option<&'static Surface> {
    SURFACES.iter().find(|s| s.key == key)
}

/// The top-level keys of a theme file the resolver understands. Anything
/// else is ignored WITH a warning (forward compatibility, § 3.3 row 5).
pub const TOP_KEYS: &[&str] = &[
    "slooper-theme",
    "name",
    "base",
    "vars",
    "chrome",
    "visuals",
    "spacing",
    "text",
    "surfaces",
    "suggest",
    "animation_time",
    // v327 (card t_ef7c20a4, ABI-minor additive): the layout-behavior block
    // (one Bool token today: layout.scale_interactables).
    "layout",
    // v331 T4 (card t_943c0c14, ABI-minor additive): the custom-element
    // layer — `overlay` (bounded drawing primitives anchored to named
    // surfaces) + `skins` (paint recipes for the control family). Absent =
    // today's behavior bit for bit; an older build warns
    // `unknown key "overlay"` / `unknown key "skins"` and loads (design
    // § 11.6 — additive keys, NO ABI bump).
    "overlay",
    "skins",
    // v330 (card t_61687f01, ABI-minor additive): the track-tint block (one
    // scalar token today: tint.track_alpha — the explicit whole-track wash).
    "tint",
    // v390 (card t_3300c7c1, ABI-minor additive): the data-palette block —
    // the MASTER OUT spectrum + meter tones (`data.*`).
    "data",
];

/// The value blocks whose members are looked up in [`TOKENS`].
pub const TOKEN_BLOCKS: &[&str] = &["chrome", "visuals", "spacing", "text", "layout", "tint", "data"];

/// `suggest.windows` keys that may be set (the MCP LIVE window toggles).
pub const WINDOW_KEYS: &[&str] = &[
    "show_rack",
    "show_mixer",
    "show_midi",
    "show_binds",
    "show_drums",
    "show_master",
];

/// One diagnostic — the unit of every failure mode in design § 3.3.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Severity {
    /// Rejects the whole theme; the built-in stays active.
    Error,
    /// Rejects one token / surface / key; the theme still loads and that
    /// value inherits the base variant.
    Warning,
}

/// One diagnostic with the author's file position.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diag {
    pub file: String,
    pub line: u32,
    pub col: u32,
    pub severity: Severity,
    pub msg: String,
}

impl Diag {
    pub fn err(file: &str, pos: crate::theme::jsonc::Pos, msg: impl Into<String>) -> Diag {
        Diag { file: file.to_string(), line: pos.line, col: pos.col, severity: Severity::Error, msg: msg.into() }
    }
    pub fn warn(file: &str, pos: crate::theme::jsonc::Pos, msg: impl Into<String>) -> Diag {
        Diag { file: file.to_string(), line: pos.line, col: pos.col, severity: Severity::Warning, msg: msg.into() }
    }
    /// The ONE error format of the whole feature (design D7):
    /// `theme "<id>": <file>:<line>:<col>: <message>`.
    pub fn render(&self, id: &str) -> String {
        format!("theme \"{id}\": {}:{}:{}: {}", self.file, self.line, self.col, self.msg)
    }
}

/// Classify a JSONC value node against a declared kind BEFORE evaluation
/// (types are checked at parse time so an expression cannot smuggle a wrong
/// type past the resolver).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    /// String literal, `$var` or `=expr`.
    OrExpr,
    /// JSON number, or `$var` / `=expr`.
    Num,
    /// Array whose two members are numbers, `$var` or `=expr`.
    Pair,
    Bool,
    Enum,
    /// Something else — reported as "expected <kind>".
    Bad,
}

pub fn shape_of(kind: &Kind, node: &crate::theme::jsonc::Node) -> Shape {
    use crate::theme::jsonc::Val;
    match (kind, &node.val) {
        (Kind::Color, Val::Str(_)) => Shape::OrExpr,
        (Kind::Num(..), Val::Num(_)) => Shape::Num,
        (Kind::Num(..), Val::Str(_)) => Shape::Num,
        (Kind::Vec2(..), Val::Arr(a)) if a.len() == 2 => Shape::Pair,
        (Kind::Bool, Val::Bool(_)) => Shape::Bool,
        (Kind::Enum(_), Val::Str(_)) => Shape::Enum,
        _ => Shape::Bad,
    }
}
