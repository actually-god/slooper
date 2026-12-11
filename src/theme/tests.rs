//! THEME-2 (card t_f90cff4d) — the custom-theme engine pins.
//!
//! Requirement -> pin mapping (the card's acceptance criteria):
//!  AC1 back-compat        → v302_theme_legacy_values_back_compat,
//!                            v302_theme_builtin_palette_equals_consts,
//!                            v302_theme_empty_resolved_apply_is_noop,
//!                            v302_theme_apply_then_restore_style_equal
//!  AC2 install/select     → v302_theme_hello_theme_loads_end_to_end,
//!                            v302_theme_mcp_ui_theme, v302_theme_scan_*,
//!                            (the click-through Settings pin lives in ui.rs)
//!  AC3 failure model      → v302_theme_syntax_error_position,
//!                            v302_theme_abi_*, v302_theme_missing_required_token,
//!                            v302_theme_unknown_key_warns,
//!                            v302_theme_out_of_range_token_rejected,
//!                            v302_theme_floor_violation_rejected,
//!                            v302_theme_var_cycle_fatal,
//!                            v302_theme_node_budget_fatal, v302_theme_depth_fatal,
//!                            v302_theme_unknown_var_rejects_token,
//!                            v302_theme_protected_surface_warns,
//!                            v302_theme_panic_injection,
//!                            v302_theme_garbage_never_panics,
//!                            v302_theme_unavailable_keeps_builtin
//!  AC4 contract file      → v302_theme_schema_file_is_a_theme,
//!                            v302_theme_tokens_table_in_schema_file
//!  law 8 floors           → v302_theme_floor_violation_rejected
//!  law 9 byte-identical   → v302_theme_apply_then_restore_style_equal
//!  D5 hot reload          → v302_theme_hot_reload_poll
//!  D5 kill-switch         → v302_theme_no_theme_env
//!  D7 echo contract       → v302_theme_echo_contract

#![cfg(test)]

use super::*;
use crate::kit;
use crate::theme::schema;
use egui::{Context, Style, Visuals};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// A sandboxed themes folder: sets `SLOOPER_THEMES_DIR` for the test and
/// restores + removes on drop. (RUST_TEST_THREADS=1, so the env swap is
/// race-free.)
struct ThemesDir {
    dir: PathBuf,
    saved: Option<String>,
}

impl ThemesDir {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("sp-theme2-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let saved = std::env::var(THEMES_DIR_ENV).ok();
        std::env::set_var(THEMES_DIR_ENV, &dir);
        Self { dir, saved }
    }
}

impl Drop for ThemesDir {
    fn drop(&mut self) {
        match &self.saved {
            Some(v) => std::env::set_var(THEMES_DIR_ENV, v),
            None => std::env::remove_var(THEMES_DIR_ENV),
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn res(src: &str) -> Result<Resolved, Vec<Diag>> {
    resolve("t.theme.jsonc", "t", src)
}

fn ok(src: &str) -> Resolved {
    match res(src) {
        Ok(r) => r,
        Err(e) => panic!(
            "expected a resolved theme: {}",
            e.iter().map(|d| d.render("t")).collect::<Vec<_>>().join("\n")
        ),
    }
}

fn errs(e: &[Diag]) -> String {
    e.iter().map(|d| d.render("t")).collect::<Vec<_>>().join("\n")
}

fn warns(r: &Resolved) -> Vec<String> {
    r.warnings.iter().map(|d| d.msg.clone()).collect()
}

fn entry_valid(id: &str) -> Entry {
    Entry {
        id: id.into(),
        file: format!("{id}.theme.jsonc"),
        stamp: (0, 0),
        name: id.into(),
        base: Base::Dark,
        valid: true,
        theme: None,
        diags: vec![],
    }
}

fn entry_invalid(id: &str, msg: &str) -> Entry {
    Entry {
        id: id.into(),
        file: format!("{id}.theme.jsonc"),
        stamp: (0, 0),
        name: String::new(),
        base: Base::Dark,
        valid: false,
        theme: None,
        diags: vec![Diag::err(
            &format!("{id}.theme.jsonc"),
            jsonc::Pos { line: 1, col: 1 },
            msg,
        )],
    }
}

fn c32(c: [u8; 4]) -> egui::Color32 {
    egui::Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3])
}

fn empty_resolved() -> Resolved {
    Resolved {
        id: "e".into(),
        name: "e".into(),
        base: Base::Dark,
        chrome: BTreeMap::new(),
        tokens: BTreeMap::new(),
        pos: BTreeMap::new(),
        surfaces: BTreeMap::new(),
        windows: BTreeMap::new(),
        warnings: vec![],
    }
}

// ── AC1: back-compat — the built-in look is untouched ─────────────────────

#[test]
fn v302_theme_legacy_values_back_compat() {
    use crate::config::Config;
    // An old config (no ui_theme key) loads exactly as before.
    let c: Config = serde_json::from_str(r##"{"theme":"light"}"##).unwrap();
    assert_eq!(c.theme, "light");
    assert_eq!(c.ui_theme, "", "absent ui_theme = built-in");
    let c2: Config = serde_json::from_str("{}").unwrap();
    assert_eq!(c2.theme, "dark");
    assert_eq!(c2.ui_theme, "");
    // Round-trip keeps the legacy field.
    let s = serde_json::to_string(&c).unwrap();
    assert!(s.contains("\"theme\":\"light\""), "{s}");
    assert!(s.contains("\"ui_theme\":\"\""), "{s}");
    // Default.
    assert_eq!(Config::default().ui_theme, "");
    assert_eq!(Config::default().theme, "dark");
}

#[test]
fn v302_theme_builtin_palette_equals_consts() {
    // Law 7: BUILTIN is built FROM the consts — every field equals it.
    let b = kit::Palette::BUILTIN;
    assert_eq!(b.accent, kit::ACCENT);
    assert_eq!(b.text, kit::TEXT);
    assert_eq!(b.muted, kit::MUTED);
    assert_eq!(b.danger, kit::DANGER);
    assert_eq!(b.destroy, kit::DESTROY);
    assert_eq!(b.warn, kit::WARN);
    assert_eq!(b.rec_on, kit::REC_ON);
    assert_eq!(b.auto, kit::AUTO);
    assert_eq!(b.caption, kit::CAPTION);
    assert_eq!(b.readout, kit::READOUT);
    assert_eq!(b.sep, kit::SEP);
    assert_eq!(b.sep_soft, kit::SEP_SOFT);
    assert_eq!(b.edge, kit::EDGE);
    assert_eq!(b.sb_track, kit::SB_TRACK);
    assert_eq!(b.sb_thumb, kit::SB_THUMB);
    assert_eq!(b.sb_thumb_hi, kit::SB_THUMB_HI);
    // The kit dark branch is byte-identical to the historical constants.
    let k = kit::Kit::of(&Visuals::dark());
    assert_eq!(k.text, kit::TEXT);
    assert_eq!(k.accent, kit::ACCENT);
    assert_eq!(k.knob_fill, c32([48, 52, 60, 255]));
    assert_eq!(k.knob_fill_hover, c32([60, 64, 74, 255]));
    assert_eq!(k.ring, kit::MUTED);
    assert_eq!(k.ring_hover, kit::TEXT);
}

#[test]
fn v302_theme_empty_resolved_apply_is_noop() {
    // Law 9: an empty theme (no tokens) leaves the Style bit-identical.
    let ctx = Context::default();
    let before: Style = (*ctx.global_style()).clone();
    let mut st = before.clone();
    apply(&mut st, &empty_resolved());
    assert_eq!(st, before, "empty resolved apply must be a no-op");
}

#[test]
fn v302_theme_apply_then_restore_style_equal() {
    // Law 9: apply a theme, deselect, the Style is bit-equal to before.
    let _dir = ThemesDir::new("restore");
    let d = default_dir();
    std::fs::write(
        d.join("flat.theme.jsonc"),
        // v304 retarget (law 10): [10,9] → [4,3] — the FINAL item_spacing
        // range is 2–4 (design § 3.1 / § 6 Wire item 5; v30 alignment law).
        r##"{"slooper-theme":1,"name":"Flat","spacing":{"item_spacing":[4,3]}}"##,
    )
    .unwrap();
    let entries = rescan(&d);
    let flat = entries.iter().find(|e| e.id == "flat").expect("flat discovered");
    assert!(flat.valid, "{:?}", flat.first_error());

    let ctx = Context::default();
    let before: Style = (*ctx.global_style()).clone();
    let mut ts = ThemeState::default();
    assert!(ts.sync(&ctx, false, "flat").is_none(), "valid theme applies silently");
    assert_ne!(*ctx.global_style(), before, "the theme changed the style");
    assert!(ctx.global_style().spacing.item_spacing.x > 3.5);
    // Deselect → byte-identical restore.
    assert!(ts.sync(&ctx, false, "builtin").is_none());
    assert_eq!(*ctx.global_style(), before, "restore must be byte-identical (law 9)");
    kit::set_active_palette(None);
}

// ── AC4: the contract file + the worked hello theme ───────────────────────

#[test]
fn v302_theme_schema_file_is_a_theme() {
    // The seeded contract file is itself a valid, warning-free theme.
    let r = resolve("theme_schema.jsonc", "schema", SCHEMA_SRC);
    match r {
        Ok(t) => assert!(t.warnings.is_empty(), "schema warnings: {:?}", warns(&t)),
        Err(e) => panic!("schema must resolve: {}", errs(&e)),
    }
}

#[test]
fn v302_theme_hello_theme_loads_end_to_end() {
    // AC4: the worked example loads end to end and changes the look.
    let _dir = ThemesDir::new("hello");
    let d = default_dir();
    prepare(&d);
    assert!(d.join(SCHEMA_FILE).exists(), "schema seeded");
    assert!(d.join("hello.theme.jsonc").exists(), "hello seeded");
    let entries = scan(&d);
    let hello = entries.iter().find(|e| e.id == "hello").expect("hello discovered");
    assert!(hello.valid, "hello rejected: {:?}", hello.first_error());
    let theme = hello.theme.as_ref().unwrap();
    assert_eq!(theme.name, "Hello");
    assert_eq!(theme.base, Base::Dark);
    // The chrome overlay resolves the $hi accent.
    let pal = kit::palette_from_chrome(&theme.chrome);
    assert_eq!(pal.accent, c32(expr::parse_hex("#8fb8ff").unwrap()));
    // Apply end to end: panel_fill becomes the theme's $bg.
    let mut st = Style::default();
    apply(&mut st, theme);
    assert_eq!(st.visuals.panel_fill, c32([0x1b, 0x1c, 0x20, 0xff]));
    assert_ne!(st, Style::default(), "hello changes the look");
    kit::set_active_palette(None);
}

#[test]
fn v302_theme_tokens_table_in_schema_file() {
    // AC4 coverage: every TOKEN/SURFACE row is documented in the schema
    // file, and every Palette field has a chrome token (a new token cannot
    // ship undocumented).
    for t in schema::TOKENS {
        assert!(SCHEMA_SRC.contains(t.key), "token {} missing from theme_schema.jsonc", t.key);
    }
    for s in schema::SURFACES {
        assert!(SCHEMA_SRC.contains(s.key), "surface {} missing from theme_schema.jsonc", s.key);
    }
    // Every Palette field ↔ a chrome.* token, present in the schema.
    let fields = [
        "accent", "text", "muted", "danger", "destroy", "warn", "rec_on", "auto", "caption",
        "readout", "sep", "sep_soft", "edge", "sb_track", "sb_thumb", "sb_thumb_hi", "knob_fill",
        "knob_fill_hover", "knob_ring", "knob_ring_hover",
    ];
    for f in fields {
        let key = format!("chrome.{f}");
        assert!(schema::token(&key).is_some(), "Palette field {f} has no chrome token");
        assert!(SCHEMA_SRC.contains(&key), "{key} missing from theme_schema.jsonc");
    }
}

/// v327 (card t_ef7c20a4): the `layout.scale_interactables` opt-in token —
/// a bool lands in the resolved token map (the read side + the UI pins ride
/// it); a NON-bool is the validate-fall-back contract: one warning diag
/// naming the key, the token never lands, the reader default (false — the
/// fixed-interactables law) stands.
#[test]
fn v327_scale_interactables_token_resolves_and_warns() {
    let good = ok(r#"{"slooper-theme":1,"layout":{"scale_interactables":true}}"#);
    assert!(good.warnings.is_empty(), "warnings: {:?}", warns(&good));
    assert_eq!(
        good.tokens.get("layout.scale_interactables"),
        Some(&TokenValue::Bool(true)),
        "the opt-in lands in the resolved tokens"
    );
    // The bundled minimal theme does NOT set it — the law is its default.
    let minimal = crate::theme::bundled_entries()
        .into_iter()
        .find(|e| e.id == "minimal")
        .expect("minimal bundled");
    let m = minimal.theme.expect("minimal resolves");
    assert!(
        !m.tokens.contains_key("layout.scale_interactables"),
        "minimal must not opt in — the fixed law is its default"
    );
    assert!(!crate::theme::scale_interactables(), "no active theme = the law");
    // A non-bool value: warning + fallback, never a silent accept.
    let bad = ok(r#"{"slooper-theme":1,"layout":{"scale_interactables":"yes"}}"#);
    assert!(
        !bad.tokens.contains_key("layout.scale_interactables"),
        "an invalid value never lands in the tokens"
    );
    assert!(
        bad.warnings
            .iter()
            .any(|d| d.msg.contains("layout.scale_interactables")
                && d.msg.contains("expects a boolean")),
        "the warning names the key + kind: {:?}",
        warns(&bad)
    );
    // The schema contract file itself still resolves warning-free with the
    // new layout block (v302 AC4 owns that file; this re-checks after v327).
    let schema = resolve("theme_schema.jsonc", "schema", SCHEMA_SRC).expect("schema resolves");
    assert!(schema.warnings.is_empty(), "schema warnings: {:?}", warns(&schema));
}

// ── AC3: the failure model, one pin per class ─────────────────────────────

#[test]
fn v302_theme_syntax_error_position() {
    // Row 3: a syntax error names file:line:col.
    let e = res("{\n  \"slooper-theme\": 1,\n  \"base\": tru\n}").unwrap_err();
    assert_eq!(e.len(), 1);
    assert_eq!(e[0].line, 3, "{}", errs(&e));
    assert!(e[0].msg.contains("tru"), "{}", errs(&e));
    assert!(e[0].render("t").contains("t.theme.jsonc:3:"), "{}", errs(&e));
}

#[test]
fn v302_theme_abi_missing_and_unsupported() {
    // Row 4: missing / unsupported ABI major rejects with a stated message.
    let e = res(r##"{"name":"x"}"##).unwrap_err();
    assert!(e[0].msg.contains("slooper-theme"), "{}", errs(&e));
    let e2 = res(r##"{"slooper-theme": 2}"##).unwrap_err();
    assert!(e2[0].msg.contains("ABI 2") && e2[0].msg.contains("supports 1"), "{}", errs(&e2));
}

#[test]
fn v302_theme_missing_required_token() {
    // AC3(d): a missing required token ("slooper-theme") is a visible error.
    let e = res("{}").unwrap_err();
    assert!(e[0].msg.contains("slooper-theme"), "{}", errs(&e));
    // An invalid base is fatal too.
    let e2 = res(r##"{"slooper-theme":1,"base":"neon"}"##).unwrap_err();
    assert!(e2[0].msg.contains("base"), "{}", errs(&e2));
}

#[test]
fn v302_theme_unknown_key_warns() {
    // Row 5: unknown keys are ignored WITH a warning (forward compat).
    let r = ok(r##"{"slooper-theme":1,"chrome":{"foo":"#fff"},"bogus":1}"##);
    let w = warns(&r);
    assert!(w.iter().any(|m| m.contains("unknown key \"chrome.foo\"")), "{w:?}");
    assert!(w.iter().any(|m| m.contains("unknown key \"bogus\"")), "{w:?}");
}

#[test]
fn v302_theme_out_of_range_token_rejected() {
    // Row 6: an out-of-range value rejects the TOKEN (base inherits), not
    // the whole theme — and says so.
    let r = ok(r##"{"slooper-theme":1,"spacing":{"item_spacing":[40,3]}}"##);
    assert!(warns(&r).iter().any(|m| m.contains("outside 2")), "{:?}", warns(&r));
    assert!(!r.tokens.contains_key("spacing.item_spacing"), "rejected token must be absent");
}

#[test]
fn v302_theme_floor_violation_rejected() {
    // Law 8 / row 7: a tone below the 3:1 floor is REJECTED with the ratio,
    // the built-in tone stays, the theme still loads.
    let r = ok(r##"{"slooper-theme":1,"chrome":{"accent":"#3a3a3a"}}"##);
    let w = warns(&r);
    assert!(
        w.iter().any(|m| m.contains("chrome.accent") && m.contains("ratio") && m.contains("3.00")),
        "{w:?}"
    );
    assert!(!r.chrome.contains_key("chrome.accent"), "the violating tone must be dropped");
    // The built-in accent survives (palette falls back to BUILTIN).
    let pal = kit::palette_from_chrome(&r.chrome);
    assert_eq!(pal.accent, kit::ACCENT);
}

#[test]
fn v302_theme_var_cycle_fatal() {
    // Row 8: a var cycle rejects the WHOLE theme.
    let e = res(r##"{"slooper-theme":1,"vars":{"a":"=$b","b":"=$a"},"chrome":{"accent":"$a"}}"##)
        .unwrap_err();
    assert!(e[0].msg.contains("var cycle"), "{}", errs(&e));
}

#[test]
fn v302_theme_node_budget_fatal() {
    // Row 8: exceeding the expression-node budget rejects the theme.
    let big = format!("{{\"slooper-theme\":1,\"chrome\":{{\"accent\":\"={}\"}}}}", "1+".repeat(5000));
    let e = res(&big).unwrap_err();
    assert!(e[0].msg.contains("budget"), "{}", errs(&e));
}

#[test]
fn v302_theme_depth_fatal() {
    // Row 8: expression nesting beyond 16 is a budget rejection.
    let deep = format!(
        "{{\"slooper-theme\":1,\"chrome\":{{\"accent\":\"={}1{}\"}}}}",
        "(".repeat(20),
        ")".repeat(20)
    );
    let e = res(&deep).unwrap_err();
    assert!(e[0].msg.contains("budget") || e[0].msg.contains("deeper"), "{}", errs(&e));
}

#[test]
fn v302_theme_unknown_var_rejects_token() {
    // Row 9: an unresolved $ref rejects the TOKEN with a warning.
    let r = ok(r##"{"slooper-theme":1,"chrome":{"accent":"$nope"}}"##);
    assert!(warns(&r).iter().any(|m| m.contains("unknown variable $nope")), "{:?}", warns(&r));
    assert!(!r.chrome.contains_key("chrome.accent"));
}

#[test]
fn v302_theme_protected_surface_warns() {
    // Row 10: a protected surface set false is refused with a warning;
    // non-protected folds are accepted.
    let r = ok(r##"{"slooper-theme":1,"surfaces":{"topbar.xruns":false}}"##);
    assert!(warns(&r).iter().any(|m| m.contains("protected")), "{:?}", warns(&r));
    assert!(!r.surfaces.contains_key("topbar.xruns"));
    let r2 = ok(r##"{"slooper-theme":1,"surfaces":{"topbar.version_row":false,"topbar.tier":"fold"}}"##);
    assert_eq!(r2.surfaces.get("topbar.version_row"), Some(&SurfaceValue::Bool(false)));
    assert_eq!(r2.surfaces.get("topbar.tier"), Some(&SurfaceValue::Str("fold".into())));
}

#[test]
fn v302_theme_suggest_windows() {
    // suggest.windows: known keys accepted, unknown keys warned.
    let r = ok(r##"{"slooper-theme":1,"suggest":{"windows":{"show_binds":false,"show_nope":true}}}"##);
    assert_eq!(r.windows.get("show_binds"), Some(&false));
    assert!(warns(&r).iter().any(|m| m.contains("unknown window key")), "{:?}", warns(&r));
}

#[test]
fn v302_theme_panic_injection() {
    // Row 12: a panic inside the resolver becomes one Diag; the app
    // continues (resolve is pure, so nothing else to restore).
    inject_panic();
    let r = res(r##"{"slooper-theme":1}"##);
    assert!(r.is_err(), "the injected panic must surface as Err");
    assert!(r.unwrap_err()[0].msg.contains("internal error"));
    // A subsequent resolve is clean (the flag is one-shot).
    assert!(res(r##"{"slooper-theme":1}"##).is_ok());
}

#[test]
fn v302_theme_garbage_never_panics() {
    // D6 / row 12: truncated + garbled input never panics the resolver.
    let base = SCHEMA_SRC;
    for (i, _) in base.char_indices().step_by(37) {
        let _ = resolve("g.theme.jsonc", "g", &base[..i]);
    }
    let _ = resolve("g.theme.jsonc", "g", "\0\x01\x02 not json {{{");
    let _ = resolve("g.theme.jsonc", "g", "");
    let _ = resolve("g.theme.jsonc", "g", "[]");
    let _ = resolve("g.theme.jsonc", "g", r##"{"slooper-theme":1,"vars":{"a":"="}}"##);
}

#[test]
fn v302_theme_unavailable_keeps_builtin() {
    // Row 13: an active theme that is missing/rejected falls back to the
    // built-in with a stated message.
    let _dir = ThemesDir::new("unavail");
    set_registry(vec![]);
    let ctx = Context::default();
    let before: Style = (*ctx.global_style()).clone();
    let mut ts = ThemeState::default();
    let msg = ts.sync(&ctx, false, "ghost");
    assert!(msg.unwrap().contains("unavailable"), "must say so");
    assert_eq!(*ctx.global_style(), before, "built-in look stays");
    kit::set_active_palette(None);
}

// ── scan / seed / registry ────────────────────────────────────────────────

#[test]
fn v302_theme_scan_missing_dir_zero() {
    // Row 1: a missing folder is zero themes, never an error.
    let entries = scan(Path::new("/nonexistent/slooper-theme2/dir"));
    assert!(entries.is_empty());
}

#[test]
fn v302_theme_scan_reserved_and_invalid_ids() {
    // Row 11: reserved + invalid ids are rejected with a message.
    let _dir = ThemesDir::new("ids");
    let d = default_dir();
    std::fs::write(d.join("dark.theme.jsonc"), r##"{"slooper-theme":1}"##).unwrap();
    std::fs::write(d.join("BAD ID.theme.jsonc"), r##"{"slooper-theme":1}"##).unwrap();
    std::fs::write(d.join("ok1.theme.jsonc"), r##"{"slooper-theme":1,"name":"Ok"}"##).unwrap();
    let entries = scan(&d);
    let dark = entries.iter().find(|e| e.id == "dark").expect("dark listed");
    assert!(!dark.valid);
    assert!(dark.first_error().unwrap().contains("reserved"), "{}", dark.first_error().unwrap());
    let bad = entries.iter().find(|e| e.id.contains("BAD")).expect("bad id listed");
    assert!(!bad.valid);
    assert!(bad.first_error().unwrap().contains("not valid"));
    let okk = entries.iter().find(|e| e.id == "ok1").expect("ok1 listed");
    assert!(okk.valid, "{:?}", okk.first_error());
}

#[test]
fn v302_theme_scan_too_large_file() {
    // Row 2: a file over the cap is rejected, named.
    let _dir = ThemesDir::new("big");
    let d = default_dir();
    let mut big = String::from(r##"{"slooper-theme":1,"pad":""##);
    big.push_str(&"a".repeat(MAX_BYTES + 10));
    big.push_str("\"}");
    std::fs::write(d.join("big.theme.jsonc"), &big).unwrap();
    let entries = scan(&d);
    let e = entries.iter().find(|e| e.id == "big").expect("big listed");
    assert!(!e.valid);
    assert!(e.first_error().unwrap().contains("too large"), "{}", e.first_error().unwrap());
}

#[test]
fn v302_theme_scan_file_cap() {
    // Row 2: more than MAX_FILES files → the first MAX_FILES scan, the rest
    // ignored with a stated note.
    let _dir = ThemesDir::new("cap");
    let d = default_dir();
    for i in 0..(MAX_FILES + 6) {
        std::fs::write(d.join(format!("t{i:03}.theme.jsonc")), r##"{"slooper-theme":1}"##).unwrap();
    }
    let entries = scan(&d);
    let real = entries.iter().filter(|e| !e.id.is_empty()).count();
    assert_eq!(real, MAX_FILES, "exactly MAX_FILES scanned");
    assert!(
        entries.iter().any(|e| e.id.is_empty() && e.first_error().unwrap().contains("too many")),
        "the ignored extras are stated"
    );
}

#[test]
fn v302_theme_hot_reload_poll() {
    // D5: the active file's (mtime, len) change is picked up by poll().
    let _dir = ThemesDir::new("hot");
    let d = default_dir();
    let f = d.join("hot.theme.jsonc");
    std::fs::write(&f, r##"{"slooper-theme":1,"spacing":{"item_spacing":[4,3]}}"##).unwrap();
    rescan(&d);
    let ctx = Context::default();
    let mut ts = ThemeState::default();
    ts.sync(&ctx, false, "hot");
    assert!(ctx.global_style().spacing.item_spacing.x < 5.0);
    // Edit the file (different length → a different stamp). v304 retarget
    // (law 10): [10,9] → [3.5,2] — the FINAL item_spacing range is 2–4
    // (design § 3.1 / § 6 Wire item 5); the new value still differs in
    // length from [4,3] so the (mtime, len) stamp changes.
    std::fs::write(&f, r##"{"slooper-theme":1,"spacing":{"item_spacing":[3.5,2]}}"##).unwrap();
    let now = std::time::Instant::now();
    assert!(ts.poll(now), "poll must notice the change");
    ts.sync(&ctx, false, "hot");
    assert!(ctx.global_style().spacing.item_spacing.x < 4.0, "re-resolved");
    kit::set_active_palette(None);
}

#[test]
fn v302_theme_no_theme_env() {
    // D5 row 15: SLOOPER_NO_THEME forces the built-in even with an id set.
    std::env::set_var(NO_THEME_ENV, "1");
    assert!(no_theme_env());
    std::env::remove_var(NO_THEME_ENV);
    assert!(!no_theme_env());

    let _dir = ThemesDir::new("noenv");
    let d = default_dir();
    std::fs::write(
        d.join("x.theme.jsonc"),
        // v304 retarget (law 10): [10,9] → [4,3] — FINAL item_spacing range
        // 2–4 (design § 3.1 / § 6 Wire item 5).
        r##"{"slooper-theme":1,"spacing":{"item_spacing":[4,3]}}"##,
    )
    .unwrap();
    rescan(&d);
    let ctx = Context::default();
    let before: Style = (*ctx.global_style()).clone();
    let mut ts = ThemeState::with_no_theme(true);
    assert!(ts.sync(&ctx, false, "x").is_none());
    assert_eq!(*ctx.global_style(), before, "the kill-switch forces built-in");
    kit::set_active_palette(None);
}

#[test]
fn v302_theme_echo_contract() {
    // D5: the reload echo is one line — counts + the first error.
    set_registry(vec![]);
    assert_eq!(echo(&[]), "themes: 0 found");
    // v323: with no rejection the first WARNING of a valid theme is named.
    let mut w = entry_valid("w");
    w.diags = vec![Diag::warn("w.theme.jsonc", jsonc::Pos { line: 4, col: 2 }, "unknown key \"x\"")];
    let e = echo(&[entry_valid("a"), w]);
    assert!(e.contains("2 found") && e.contains("1 warning") && e.contains("w.theme.jsonc:4:2"), "{e}");
    let entries = vec![entry_valid("a"), entry_invalid("b", "boom at 1:1")];
    let e = echo(&entries);
    assert!(e.contains("1 valid") && e.contains("1 rejected") && e.contains("boom at 1:1"), "{e}");
    // choices: builtin + discovered ids.
    set_registry(entries.clone());
    let ch = choices();
    assert_eq!(ch[0], BUILTIN_ID);
    assert!(ch.contains(&"a".to_string()) && ch.contains(&"b".to_string()), "{ch:?}");
    set_registry(vec![]);
}

// ── MCP settings surface ──────────────────────────────────────────────────

#[test]
fn v302_theme_mcp_ui_theme() {
    use crate::mcp::testkit::{is_error, structured};
    use crate::ui::headless_app;
    use serde_json::json;

    let _dir = ThemesDir::new("mcp");
    let d = default_dir();
    std::fs::write(
        d.join("flat.theme.jsonc"),
        // v304 retarget (law 10): [10,9] → [4,3] — FINAL item_spacing range
        // 2–4 (design § 3.1 / § 6 Wire item 5).
        r##"{"slooper-theme":1,"name":"Flat","spacing":{"item_spacing":[4,3]}}"##,
    )
    .unwrap();

    let mut app = headless_app("v302mcp");
    // The boot scan published the registry from the sandbox folder.
    let s = structured(&mut app, "settings.list", json!({}));
    let arr = s["settings"].as_array().unwrap();
    let ui = arr.iter().find(|e| e["name"] == "ui_theme").expect("ui_theme listed");
    assert_eq!(ui["requires_restart"], false, "ui_theme is LIVE");
    let choices = ui["choices"].as_array().unwrap();
    assert_eq!(choices[0], json!("builtin"));
    assert!(choices.iter().any(|c| c == "flat"), "discovered id listed: {choices:?}");
    // The legacy `theme` setting is untouched.
    let th = arr.iter().find(|e| e["name"] == "theme").unwrap();
    assert_eq!(th["choices"], json!(["dark", "light"]));

    // An unknown id is refused.
    let r = is_error(&mut app, "settings.set", json!({"name": "ui_theme", "value": "nope"}));
    assert!(r["message"].as_str().unwrap().contains("ui_theme must be one of"), "{r}");

    // A valid id applies live + persists.
    structured(&mut app, "settings.set", json!({"name": "ui_theme", "value": "flat"}));
    assert_eq!(app.ui_theme, "flat");
    let cfg = std::fs::read_to_string(crate::config::Config::path()).unwrap();
    assert!(cfg.contains("\"ui_theme\": \"flat\""), "{cfg}");
    // "builtin" normalises to the on-disk empty id.
    structured(&mut app, "settings.set", json!({"name": "ui_theme", "value": "builtin"}));
    assert_eq!(app.ui_theme, "");
}
// THEME-5 (card t_f71d844f) — the docs cannot drift from the engine.
//
//   AC2 doc-coverage → v315_theming_guide_documents_every_hook
//   AC1 no invented behavior → v315_theming_guide_examples_all_resolve

/// THEME-5 (card t_f71d844f): `docs/THEMING.md` is the author guide. Every
/// public token, surface, top-level key, window key, reserved id and
/// expression function must appear in it — a hook that ships without a doc
/// row fails here (docs cannot drift from the engine).
#[test]
fn v315_theming_guide_documents_every_hook() {
    let doc = include_str!("../../docs/THEMING.md");
    let missing: Vec<&str> = schema::TOKENS
        .iter()
        .map(|t| t.key)
        .chain(schema::SURFACES.iter().map(|s| s.key))
        .chain(schema::TOP_KEYS.iter().copied())
        .chain(schema::WINDOW_KEYS.iter().copied())
        .chain(super::RESERVED_IDS.iter().copied())
        .filter(|k| !doc.contains(k))
        .collect();
    assert!(
        missing.is_empty(),
        "docs/THEMING.md is missing hooks: {missing:?}"
    );

    // Every expression function: documented AND actually dispatched by the
    // engine (both directions — a renamed/removed function cannot linger in
    // the guide either).
    let src = include_str!("expr.rs");
    let eval = src
        .split("Ex::Call(name, args) =>")
        .nth(1)
        .expect("expr.rs has the call dispatcher");
    let end = eval
        .find("unknown function")
        .map(|i| i + 16)
        .expect("dispatcher end");
    let dispatch = &eval[..end];
    let expected = [
        "mix", "lighten", "darken", "alpha", "rgb", "rgba", "min", "max", "clamp", "contrast",
        "ensure_contrast",
    ];
    for f in expected {
        assert!(
            doc.contains(&format!("`{f}`")),
            "expression function {f}() is undocumented in docs/THEMING.md"
        );
        assert!(
            dispatch.contains(&format!("\"{f}\"")),
            "{f}() is no longer dispatched — remove it from docs/THEMING.md"
        );
    }
    // No dispatcher arm may go undocumented: every quoted name in the match
    // arms must be one of the documented set.
    let mut seen: Vec<String> = Vec::new();
    for (at, _) in dispatch.match_indices('"') {
        let rest = &dispatch[at + 1..];
        let Some(close) = rest.find('"') else { break };
        let name = &rest[..close];
        let after = &rest[close + 1..];
        if !after.starts_with(" =>") && !after.starts_with(" | \"") {
            continue;
        }
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphabetic() || c == '_') {
            continue;
        }
        if !seen.iter().any(|s: &String| s == name) {
            seen.push(name.to_string());
        }
    }
    assert!(!seen.is_empty(), "no dispatcher arms parsed — the scan is broken");
    for name in &seen {
        assert!(
            expected.contains(&name.as_str()),
            "expression function {name}() dispatches but is undocumented in docs/THEMING.md"
        );
    }
}

/// Every `jsonc` block the guide shows as a theme must resolve with ZERO
/// warnings — the guide cannot teach a snippet the engine rejects.
#[test]
fn v315_theming_guide_examples_all_resolve() {
    let doc = include_str!("../../docs/THEMING.md");
    let mut n = 0usize;
    let mut parts = doc.split("```jsonc\n");
    parts.next();
    for part in parts {
        let body = part.split("```").next().expect("closed fence");
        let trimmed = body.trim();
        if !trimmed.starts_with('{') {
            continue; // the expression-grammar fence
        }
        n += 1;
        match resolve("THEMING.md", "guide", body) {
            Ok(r) => {
                let w: Vec<String> = r.warnings.iter().map(|d| d.render("guide")).collect();
                assert!(
                    w.is_empty(),
                    "docs/THEMING.md example #{n} warns: {w:?}\n---\n{body}"
                );
            }
            Err(e) => {
                let m: Vec<String> = e.iter().map(|d| d.render("guide")).collect();
                panic!(
                    "docs/THEMING.md example #{n} does not resolve: {m:?}\n---\n{body}"
                );
            }
        }
    }
    assert!(n >= 5, "expected the guide's theme examples, found {n}");
}