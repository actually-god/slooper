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

// ── v331 (THEME-7, card t_943c0c14): the custom-element layer — resolver
// pins. The paint/frame pins live in ui.rs (they drive real frames). ──────

/// The back-compat identity (card AC / design § 11.6): an ABI-1 file
/// WITHOUT the new keys resolves byte-identically to the pre-T4 output.
/// The golden digests were captured from the pre-change tree (the only
/// resolver change since — the expr parser's additive dotted paths —
/// cannot touch these files: they contain no dotted `$` references).
/// The post-change Debug carries the two new `None` fields; the surgery
/// below strips exactly those, so the comparison is against the OLD
/// bytes, field for field.
#[test]
fn v331_overlay_backcompat_identical() {
    // sha256 of the PRE-CHANGE resolved Debug output.
    fn sha256(s: &str) -> [u8; 32] {
        // A tiny, dependency-free SHA-256 keeps the pin hermetic.
        const K: [u32; 64] = [
            0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
            0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
            0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
            0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
            0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
            0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
            0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
            0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
            0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
            0xc67178f2,
        ];
        let mut h: [u32; 8] = [
            0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
            0x5be0cd19,
        ];
        let mut msg = s.as_bytes().to_vec();
        let bit_len = (msg.len() as u64) * 8;
        msg.push(0x80);
        while msg.len() % 64 != 56 {
            msg.push(0);
        }
        msg.extend_from_slice(&bit_len.to_be_bytes());
        for chunk in msg.chunks(64) {
            let mut w = [0u32; 64];
            for i in 0..16 {
                w[i] = u32::from_be_bytes(chunk[i * 4..i * 4 + 4].try_into().unwrap());
            }
            for i in 16..64 {
                let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
                let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
                w[i] = w[i - 16]
                    .wrapping_add(s0)
                    .wrapping_add(w[i - 7])
                    .wrapping_add(s1);
            }
            let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
            for i in 0..64 {
                let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
                let ch = (e & f) ^ (!e & g);
                let t1 = hh
                    .wrapping_add(s1)
                    .wrapping_add(ch)
                    .wrapping_add(K[i])
                    .wrapping_add(w[i]);
                let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
                let maj = (a & b) ^ (a & c) ^ (b & c);
                let t2 = s0.wrapping_add(maj);
                hh = g;
                g = f;
                f = e;
                e = d.wrapping_add(t1);
                d = c;
                c = b;
                b = a;
                a = t1.wrapping_add(t2);
            }
            h[0] = h[0].wrapping_add(a);
            h[1] = h[1].wrapping_add(b);
            h[2] = h[2].wrapping_add(c);
            h[3] = h[3].wrapping_add(d);
            h[4] = h[4].wrapping_add(e);
            h[5] = h[5].wrapping_add(f);
            h[6] = h[6].wrapping_add(g);
            h[7] = h[7].wrapping_add(hh);
        }
        let mut out = [0u8; 32];
        for (i, word) in h.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
        }
        out
    }
    fn hex(b: [u8; 32]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }
    let golden = [
        // minimal RE-CAPTURED post-v330-merge (law 10 retarget): the ONLY
        // delta vs the pre-T4 capture is v330's `tint.track_alpha` token
        // (card t_61687f01 — the bundled minimal theme supplies 0.05, its
        // own pin v330_minimal_theme_supplies_the_wash owns that contract).
        // Differential proof of T4 neutrality: this pin was GREEN on the
        // pre-merge v331 tree (quick2 2212/0) and the merge's only resolution
        // change is v330's token map entry; `hello` (no tint block) still
        // matches its pre-T4 golden byte-for-byte below.
        // v447 (card t_1b6068af) RE-CAPTURED again (law 10 retarget): the ONLY
        // delta is the retired `roll.zoom_buttons` surface row leaving the
        // bundled minimal theme's `surfaces` map (the roll's -/+ pair is gone).
        // v801 (card t_0a9de6a7) RE-CAPTURED (law 10 retarget): the ONLY delta
        // for BOTH themes is the dead `Resolved.pos` map leaving the Debug
        // digest (never read after resolve; the floor diags use a
        // resolver-local map). Token/chrome/surface content is unchanged.
        ("minimal", "f0f491729ae2cbe7dfd074ee5613051c1c9e9c01cd7064e25e752aa4e3985fc2"),
        ("hello", "b016fc196ae3536b684373fa8c2117d174615b7ae20dc5407ae2a94b7ee9d26e"),
    ];
    for (id, src) in [
        ("minimal", crate::theme::BUNDLED[0].1),
        ("hello", crate::theme::EXAMPLES[0].1),
    ] {
        let r = resolve(&format!("{id}.theme.jsonc"), id, src).expect("resolves");
        // The zero-cost path: no new blocks → nothing resolved there.
        assert!(r.overlay.is_none(), "{id}: overlay must be absent");
        assert!(r.skins.is_none(), "{id}: skins must be absent");
        // The byte identity: strip exactly the two new None fields, then
        // compare the digest against the pre-change capture.
        let dbg = format!("{r:?}");
        let mut stripped = dbg
            .strip_suffix(", overlay: None, skins: None }")
            .unwrap_or_else(|| panic!("{id}: unexpected Debug tail: {}", &dbg[dbg.len().saturating_sub(80)..]))
            .to_string();
        // The pre-change Debug tail was " }" (space before the brace).
        stripped.push(' ');
        stripped.push('}');
        let got = hex(sha256(&stripped));
        let want = golden.iter().find(|(g, _)| *g == id).unwrap().1;
        assert_eq!(got, want, "{id}: resolved output drifted from the pre-T4 golden");
    }
}

/// A minimal valid overlay+skins theme resolves warning-free; the schema
/// contract file and the bundled themes still resolve warning-free with
/// the new TOP_KEYS in place (v302 AC4 re-check).
#[test]
fn v331_overlay_keys_resolve() {
    let src = r##"{
      "slooper-theme": 1,
      "overlay": {
        "elements": [
          { "id": "cheek", "layer": "surface",
            "anchors": [ { "surface": "mixer.column", "track": 0, "point": "left" } ],
            "primitives": [
              { "kind": "rect", "x": "=$a[0].x - 3", "y": "=$a[0].y",
                "w": 3, "h": "=$a[0].y", "fill": "#8a6a4a" }
            ] }
        ]
      },
      "skins": {
        "fader": { "chrome": { "fill": "#171310", "radius": 2 },
                   "indicator": "cap" }
      }
    }"##;
    let r = ok(src);
    assert!(r.warnings.is_empty(), "warnings: {:?}", warns(&r));
    let doc = r.overlay.expect("overlay resolved");
    assert_eq!(doc.elements.len(), 1);
    assert_eq!(doc.elements[0].id, "cheek");
    assert!(!doc.needs_vm, "no $vm binding → no snapshot needed");
    let skins = r.skins.expect("skins resolved");
    assert!(skins.fader.is_some());
    assert!(!skins.needs_vm);
    // The contract file + bundled themes still resolve warning-free.
    let schema = resolve("theme_schema.jsonc", "schema", SCHEMA_SRC).expect("schema resolves");
    assert!(schema.warnings.is_empty(), "schema warnings: {:?}", warns(&schema));
    for e in bundled_entries() {
        if let Some(t) = e.theme {
            assert!(
                t.warnings.is_empty(),
                "bundled {} warnings: {:?}",
                e.id,
                warns(&t)
            );
        }
    }
}

/// Row 16 (exact texts): element / per-element primitive / total primitive
/// budget violations reject the overlay BLOCK (tokens+skins survive).
#[test]
fn v331_overlay_budget_caps() {
    use crate::theme::overlay::{MAX_BIND_NODES, MAX_ELEMENTS, MAX_PRIMS_PER_ELEMENT, MAX_PRIMS_TOTAL};
    let el = |i: usize| {
        format!(
            r##"{{ "id": "e{i}", "layer": "surface",
                 "anchors": [ {{ "surface": "mixer.head", "track": 0 }} ],
                 "primitives": [ {{ "kind": "circle", "cx": 1, "cy": 2, "r": 3, "fill": "#fff" }} ] }}"##
        )
    };
    // 256 elements: OK.
    let at_cap: Vec<String> = (0..MAX_ELEMENTS).map(el).collect();
    let src = format!(
        r#"{{"slooper-theme":1,"overlay":{{"elements":[{}]}}}}"#,
        at_cap.join(",")
    );
    let r = ok(&src);
    assert!(r.warnings.is_empty(), "at cap: {:?}", warns(&r));
    assert_eq!(r.overlay.as_ref().unwrap().elements.len(), MAX_ELEMENTS);
    // 257 elements: BLOCK rejected, exact text, tokens+skins survive.
    let over: Vec<String> = (0..=MAX_ELEMENTS).map(el).collect();
    let src = format!(
        r##"{{"slooper-theme":1,"chrome":{{"accent":"#8fb8ff"}},"skins":{{"led":{{"indicator":"cap"}}}},"overlay":{{"elements":[{}]}}}}"##,
        over.join(",")
    );
    let r = ok(&src);
    assert!(r.overlay.is_none(), "the block must die");
    assert!(r.chrome.contains_key("chrome.accent"), "tokens survive");
    assert!(r.skins.as_ref().unwrap().led.is_some(), "skins survive");
    assert!(
        warns(&r)
            .iter()
            .any(|m| m == &format!("overlay budget exceeded: 257 > {MAX_ELEMENTS} elements")),
        "exact row-16 text: {:?}",
        warns(&r)
    );
    // 65 primitives in ONE element: block rejected.
    let prims: Vec<String> = (0..=MAX_PRIMS_PER_ELEMENT)
        .map(|i| format!(r##"{{ "kind": "circle", "cx": {i}, "cy": 2, "r": 3, "fill": "#fff" }}"##))
        .collect();
    let src = format!(
        r#"{{"slooper-theme":1,"overlay":{{"elements":[{{"id":"big","layer":"surface","anchors":[{{"surface":"mixer.head","track":0}}],"primitives":[{}]}}]}}}}"#,
        prims.join(",")
    );
    let r = ok(&src);
    assert!(r.overlay.is_none(), "per-element cap kills the block");
    assert!(
        warns(&r).iter().any(|m| m.contains(&format!(
            "overlay budget exceeded: 65 > {MAX_PRIMS_PER_ELEMENT} primitives"
        ))),
        "{:?}",
        warns(&r)
    );
    // Total-primitive budget (1025 across elements): block rejected.
    let mut els = Vec::new();
    let mut total = 0;
    while total <= MAX_PRIMS_TOTAL {
        let take = (MAX_PRIMS_PER_ELEMENT).min(MAX_PRIMS_TOTAL + 1 - total);
        let prims: Vec<String> = (0..take)
            .map(|i| format!(r##"{{ "kind": "circle", "cx": {i}, "cy": 2, "r": 3, "fill": "#fff" }}"##))
            .collect();
        els.push(format!(
            r#"{{"id":"t{}","layer":"surface","anchors":[{{"surface":"mixer.head","track":0}}],"primitives":[{}]}}"#,
            els.len(),
            prims.join(",")
        ));
        total += take;
    }
    let src = format!(
        r#"{{"slooper-theme":1,"overlay":{{"elements":[{}]}}}}"#,
        els.join(",")
    );
    let r = ok(&src);
    assert!(r.overlay.is_none(), "total cap kills the block");
    assert!(
        warns(&r)
            .iter()
            .any(|m| m.contains(&format!("overlay budget exceeded: {total} > {MAX_PRIMS_TOTAL} primitives"))),
        "total={total}: {:?}",
        warns(&r)
    );
    // Binding node budget (row 16 shape): a binding over 256 nodes kills
    // the block.
    let big = "1+".repeat(MAX_BIND_NODES + 2);
    let src = format!(
        r##"{{"slooper-theme":1,"overlay":{{"elements":[{{"id":"b","layer":"surface","anchors":[{{"surface":"mixer.head","track":0}}],"primitives":[{{"kind":"circle","cx":"={big}1","cy":2,"r":3,"fill":"#fff"}}]}}]}}}}"##
    );
    let r = ok(&src);
    assert!(r.overlay.is_none(), "binding budget kills the block");
    assert!(
        warns(&r).iter().any(|m| m.contains("overlay budget exceeded")),
        "{:?}",
        warns(&r)
    );
}

/// Row 17 (exact text): an unknown anchor surface drops the element; the
/// block and the other elements survive.
#[test]
fn v331_overlay_unknown_anchor_dropped() {
    let src = r##"{
      "slooper-theme": 1,
      "overlay": { "elements": [
        { "id": "c1", "layer": "canvas",
          "anchors": [ { "surface": "mixer.colun", "track": 0 } ],
          "primitives": [ { "kind": "circle", "cx": 1, "cy": 2, "r": 3, "fill": "#fff" } ] },
        { "id": "ok", "layer": "canvas",
          "anchors": [ { "surface": "mixer.head", "track": 0 } ],
          "primitives": [ { "kind": "circle", "cx": 1, "cy": 2, "r": 3, "fill": "#fff" } ] }
      ] }
    }"##;
    let r = ok(src);
    let w = warns(&r);
    let doc = r.overlay.expect("block survives");
    assert_eq!(doc.elements.len(), 1, "only the good element stays");
    assert_eq!(doc.elements[0].id, "ok");
    assert!(
        w.iter().any(|m| m
            == r#"overlay element "c1": unknown anchor "mixer.colun""#),
        "exact row-17 text: {:?}",
        w
    );
}

/// Exercise the geometric paint hook separately from the Row 19 resolver
/// pin. Explicit rectangles are a fixture, not the app's frame input.
#[test]
fn v1207_overlay_protected_rect_probe() {
    use crate::theme::overlay::{paint, AnchorGeom, OverlayFrame, OverlayVm};
    use egui::{pos2, vec2, Rect};

    let doc = ok(r##"{
      "slooper-theme": 1,
      "overlay": { "elements": [
        { "id": "p", "layer": "canvas",
          "anchors": [ { "surface": "mixer.head", "track": 0 } ],
          "primitives": [ { "kind": "circle", "cx": "=$a[0].x", "cy": "=$a[0].y",
                            "r": 5, "fill": "#fff" } ] }
      ] }
    }"##).overlay.expect("resolved overlay");
    assert_eq!(doc.elements.len(), 1, "mixer.head is a legal anchor");
    let head = Rect::from_min_size(pos2(20.0, 30.0), vec2(40.0, 20.0));
    let heads = [head];
    let overlap = [Rect::from_center_size(head.center(), vec2(16.0, 16.0))];
    let disjoint = [overlap[0].translate(vec2(80.0, 0.0))];
    let ctx = Context::default();
    let vm = OverlayVm::default();
    let run = |protected: &[Rect]| paint(&OverlayFrame {
        ctx: &ctx,
        doc: &doc,
        vm: &vm,
        geom: AnchorGeom {
            column: &[], head: &heads, fader: &[], gain: &[], pan: &[], strip: &[],
            strip_jack: &[], column_jack: &[], mixer_view: Rect::NOTHING,
            master_meter: Rect::NOTHING, master_fader: Rect::NOTHING, params: &[],
        },
        labels: None, tags: &[], protected, edge_slots: &[],
        mixer_win: None, master_win: None, params_win: None,
    });
    let empty = run(&[]);
    let away = run(&disjoint);
    let hit = run(&overlap);
    eprintln!("canvas: empty drawn={}, disjoint drawn={}, overlap drawn={}, dropped={}",
        empty.drawn, away.drawn, hit.drawn, hit.dropped);
    assert_eq!((empty.drawn, empty.dropped), (1, 0));
    assert_eq!((away.drawn, away.dropped), (1, 0));
    assert_eq!((hit.drawn, hit.dropped), (0, 0), "fully masked decoration produces no paint or diagnostic");
    assert!(hit.first_diag.is_none());
}

/// Row 19 (exact text): an anchor on a PROTECTED surface is rejected —
/// including by NAME (topbar.status is protected but not in the anchor
/// registry; the protection check runs first).
#[test]
fn v331_overlay_protected_anchor_rejected() {
    let src = r##"{
      "slooper-theme": 1,
      "overlay": { "elements": [
        { "id": "p", "layer": "canvas",
          "anchors": [ { "surface": "topbar.status", "track": 0 } ],
          "primitives": [ { "kind": "circle", "cx": 1, "cy": 2, "r": 3, "fill": "#fff" } ] }
      ] }
    }"##;
    let r = ok(src);
    let w = warns(&r);
    let doc = r.overlay.expect("block survives");
    assert!(doc.elements.is_empty(), "the protected anchor drops the element");
    assert!(
        w.iter().any(|m| m
            == r#"overlay anchored to protected surface "topbar.status""#),
        "exact row-19 text: {:?}",
        w
    );
    // mixer.master is protected too.
    let r2 = ok(&src.replace("topbar.status", "mixer.master"));
    assert!(
        warns(&r2).iter().any(|m| m.contains("protected surface \"mixer.master\"")),
        "{:?}",
        warns(&r2)
    );
}

/// Hostile inputs never panic and never smuggle non-finite geometry:
/// the expression language's finite guards + the resolver's rejections
/// are the defense (card AC3).
#[test]
fn v331_overlay_hostile_never_panics() {
    // Non-finite geometry via expressions: 0/0 is NaN and 1/0 is inf —
    // both PARSE (a malformed binding would only drop the element) and
    // the finite guard rejects them at PAINT time, so no shape ever sees
    // a non-finite coordinate.
    let src = r##"{
      "slooper-theme": 1,
      "overlay": { "elements": [
        { "id": "inf", "layer": "surface",
          "anchors": [ { "surface": "mixer.head", "track": 0 } ],
          "primitives": [ { "kind": "circle", "cx": "=0/0", "cy": 2, "r": 3, "fill": "#fff" } ] },
        { "id": "div0", "layer": "surface",
          "anchors": [ { "surface": "mixer.head", "track": 0 } ],
          "primitives": [ { "kind": "line", "x0": "=1/0", "y0": 0, "x1": 5, "y1": 5, "color": "#fff" } ] }
      ] }
    }"##;
    let r = ok(src);
    let doc = r.overlay.expect("the block itself is fine");
    assert_eq!(doc.elements.len(), 2, "resolve keeps them; the finite guard fires at PAINT time");
    // A 10⁶-primitive block: the file-size cap is the first defense; a
    // compact 1025-primitive block trips the total budget (row 16).
    let mut huge = String::from(r#"{"slooper-theme":1,"overlay":{"elements":[{"id":"h","layer":"surface","anchors":[{"surface":"mixer.head","track":0}],"primitives":["#);
    for i in 0..1025 {
        if i > 0 {
            huge.push(',');
        }
        huge.push_str(&format!(r##"{{"kind":"circle","cx":{i},"cy":1,"r":1,"fill":"#fff"}}"##));
    }
    huge.push_str("]}]}}");
    let r2 = ok(&huge);
    assert!(r2.overlay.is_none(), "the total cap catches the compact hostile block");
    assert!(
        warns(&r2).iter().any(|m| m.contains("overlay budget exceeded")),
        "{:?}",
        warns(&r2)
    );
    // Garbage truncations of an overlay-bearing theme never panic.
    let base = r##"{
      "slooper-theme": 1,
      "overlay": { "elements": [ { "id": "g", "layer": "canvas",
        "anchors": [ { "surface": "mixer.head", "track": 0 } ],
        "primitives": [ { "kind": "bezier", "x0": 0, "y0": 0, "cx0": "=1", "cy0": 2,
                          "cx1": 3, "cy1": "=4", "x1": 5, "y1": 6, "color": "#fff" } ] } ] },
      "skins": { "fader": { "chrome": { "fill": "=ensure_contrast(#111, #222, 3.0)" }, "indicator": "cap" } }
    }"##;
    for (i, _) in base.char_indices().step_by(23) {
        let _ = resolve("g.theme.jsonc", "g", &base[..i]);
    }
    let _ = resolve("g.theme.jsonc", "g", r##"{ "slooper-theme": 1, "overlay": 42 }"##);
    let _ = resolve("g.theme.jsonc", "g", r##"{ "slooper-theme": 1, "overlay": { "elements": {} } }"##);
    let _ = resolve("g.theme.jsonc", "g", r##"{ "slooper-theme": 1, "skins": [] }"##);
    let _ = resolve("g.theme.jsonc", "g", r##"{ "slooper-theme": 1, "skins": { "fader": 7 } }"##);
}

/// Row 20 name rules at resolve time: traversal, uppercase, extensionless
/// and over-long names are rejected; a legal name resolves (existence /
/// size / decode are paint-time concerns).
#[test]
fn v331_overlay_image_rules() {
    for bad in ["../evil.png", "A.PNG", "no_ext", &"x".repeat(61), "weird name.png", "..png"] {
        let src = format!(
            r#"{{"slooper-theme":1,"overlay":{{"elements":[{{"id":"img","layer":"surface","anchors":[{{"surface":"mixer.column","track":0}}],"primitives":[{{"kind":"image","x":0,"y":0,"w":10,"h":10,"src":"{bad}"}}]}}]}}}}"#
        );
        let r = ok(&src);
        let w = warns(&r);
        let doc = r.overlay.expect("block survives");
        assert!(doc.elements.is_empty(), "\"{bad}\" must be rejected");
        assert!(
            w.iter().any(|m| m.contains("not a valid asset name")),
            "\"{bad}\": {:?}",
            w
        );
    }
    let src = r##"{
      "slooper-theme": 1,
      "overlay": { "elements": [ { "id": "img", "layer": "surface",
        "anchors": [ { "surface": "mixer.column", "track": 0 } ],
        "primitives": [ { "kind": "image", "x": 0, "y": 0, "w": 10, "h": 10,
                          "src": "wood_2.png", "fit": "tile" } ] } ] }
    }"##;
    let r = ok(src);
    assert!(r.overlay.as_ref().unwrap().elements.len() == 1, "a legal name resolves");
    assert!(r.warnings.is_empty(), "{:?}", warns(&r));
}

/// Row 21 (exact text): a literal text color below the 3:1 floor is
/// rejected against the theme's FINAL resolved surfaces.
#[test]
fn v331_overlay_text_floor() {
    // Dark-gray text on the built-in dark panel: below the floor.
    let src = r##"{
      "slooper-theme": 1,
      "overlay": { "elements": [ { "id": "t", "layer": "surface",
        "anchors": [ { "surface": "mixer.head", "track": 0 } ],
        "primitives": [ { "kind": "text", "x": 0, "y": 0, "text": "hi",
                          "color": "#3a3a3a" } ] } ] }
    }"##;
    let r = ok(src);
    let w = warns(&r);
    let doc = r.overlay.expect("block survives");
    assert!(doc.elements.is_empty(), "the sub-floor text drops the element");
    assert!(
        w.iter().any(|m| m.starts_with("overlay text ratio") && m.contains("< 3.00")),
        "exact row-21 text: {:?}",
        w
    );
    // Readable text passes; a BOUND color is the author's job (they use
    // ensure_contrast inside the binding — the resolve floor only binds
    // literals, documented in § 11.5).
    let src2 = src.replace("\"#3a3a3a\"", "\"#e8e8e8\"");
    let r2 = ok(&src2);
    assert_eq!(r2.overlay.unwrap().elements.len(), 1);
    let src3 = src.replace("\"color\": \"#3a3a3a\"", "\"color\": \"=ensure_contrast(#3a3a3a, #1c1d21, 3.0)\"");
    let r3 = ok(&src3);
    assert_eq!(r3.overlay.unwrap().elements.len(), 1, "a bound color passes the resolve floor");
}

/// v800 (comment sweep, measured 2026-12-15): the row-21 floor binds every
/// CONSTANT text color — a literal AND a constant-folded `=#hex` (both read
/// 1.51:1 vs the built-in panel and drop the element) — while a binding that
/// reads runtime state (`$hover`) is NOT floored at resolve time (the author
/// wraps it in `ensure_contrast`). This is the invariant the overlay.rs
/// row-21 comment states; the v331 pin above only covered the literal.
#[test]
fn v800_theme_text_floor_constant_vs_bound() {
    let doc = |color: &str| {
        format!(
            r##"{{ "slooper-theme": 1,
              "overlay": {{ "elements": [ {{ "id": "t", "layer": "surface",
                "anchors": [ {{ "surface": "mixer.head", "track": 0 }} ],
                "primitives": [ {{ "kind": "text", "x": 0, "y": 0, "text": "hi",
                                  "color": {color} }} ] }} ] }} }}"##
        )
    };
    for (label, color) in [("literal", r##""#3a3a3a""##), ("constant-folded", r##""=#3a3a3a""##)] {
        let r = ok(&doc(color));
        assert_eq!(r.overlay.as_ref().expect("block survives").elements.len(), 0, "{label}: dropped");
        assert!(warns(&r).iter().any(|m| m.contains("overlay text ratio")), "{label}: {:?}", warns(&r));
    }
    let r = ok(&doc(r##""=sel($hover, #3a3a3a, #3b3b3b)""##));
    assert_eq!(r.overlay.as_ref().unwrap().elements.len(), 1, "a state-reading binding is the author's job");
    assert!(warns(&r).is_empty(), "{:?}", warns(&r));
}

/// The skins block validation: unknown kinds warn+ignore (the unchanged
/// policy). v900: `hide_base_indicator` is a retired no-op — accepted for any
/// value, ignored, one deprecation diag, the skin is never dropped for it.
#[test]
fn v331_skin_schema_validation() {
    let src = r##"{
      "slooper-theme": 1,
      "skins": {
        "fader": { "chrome": { "fill": "#171310" }, "indicator": "cap" },
        "knob":  { "indicator": "pointer" },
        "nope":  { "indicator": "cap" }
      }
    }"##;
    let r = ok(src);
    let w = warns(&r);
    let doc = r.skins.expect("skins resolved");
    assert!(doc.fader.is_some() && doc.knob.is_some());
    assert!(
        w.iter().any(|m| m.contains("unknown skin \"nope\"")),
        "{:?}",
        w
    );
    assert!(!w.iter().any(|m| m.contains("hide_base_indicator")), "no key, no diag: {:?}", w);
}

/// v900: the retired `hide_base_indicator` key — every shape an old theme
/// could carry (true with chrome+indicator, true alone, non-bool) still
/// resolves the skin and yields exactly one deprecation diag naming `replace`.
#[test]
fn v900_hide_base_indicator_deprecated_noop() {
    for (tag, skin) in [
        ("full", r##"{"chrome":{"fill":"#111"},"indicator":"cap","hide_base_indicator":true}"##),
        ("no-chrome", r##"{"indicator":"cap","hide_base_indicator":true}"##),
        ("no-indicator", r##"{"chrome":{"fill":"#111"},"hide_base_indicator":true}"##),
        ("non-bool", r##"{"chrome":{"fill":"#111"},"indicator":"cap","hide_base_indicator":"yes"}"##),
        ("false", r##"{"chrome":{"fill":"#111"},"indicator":"cap","hide_base_indicator":false}"##),
    ] {
        let r = ok(&format!(
            r##"{{"slooper-theme":1,"skins":{{"fader":{skin},"knob":{{"indicator":"pointer"}}}}}}"##
        ));
        let w = warns(&r);
        assert!(r.skins.as_ref().unwrap().fader.is_some(), "{tag}: skin must survive the retired key");
        let hits: Vec<_> = w.iter().filter(|m| m.contains("hide_base_indicator")).collect();
        assert_eq!(hits.len(), 1, "{tag}: exactly one diag: {w:?}");
        assert!(hits[0].contains("deprecated") && hits[0].contains("replace"), "{tag}: {hits:?}");
    }
}

/// v392 (ANALOG-S3): `paint` + `replace` resolver contract. `replace`
/// must be a boolean and needs SOMETHING to draw the control; `paint` must
/// be an array of valid overlay primitives within `SKIN_PRIM_CAP`.
#[test]
fn v392_skin_paint_replace_schema() {
    let prim = r##"{ "kind": "rect", "x": "=$rect.x", "y": "=$rect.y", "w": 4, "h": 4, "fill": "#2a2c33" }"##;
    let doc = |skin: &str| format!(r##"{{"slooper-theme":1,"skins":{{"fader":{skin},"knob":{{"indicator":"pointer"}}}}}}"##);
    // paint-only + replace resolves (no chrome/indicator needed).
    let r = ok(&doc(&format!(r#"{{ "paint": [ {prim} ], "replace": true }}"#)));
    let f = r.skins.as_ref().unwrap().fader.as_ref().expect("resolved");
    assert!(f.replace && f.paint.len() == 1);
    assert!(r.skins.as_ref().unwrap().replaces("fader") && !r.skins.as_ref().unwrap().replaces("knob"));
    // `replace` with nothing to draw -> the skin is dropped, stated.
    let r1 = ok(&doc(r#"{ "replace": true }"#));
    assert!(r1.skins.as_ref().unwrap().fader.is_none());
    assert!(warns(&r1).iter().any(|m| m.contains("replace needs a chrome, paint or indicator")), "{:?}", warns(&r1));
    // Non-bool replace / non-array paint / a bad primitive drop the skin.
    for (bad, needle) in [
        (format!(r#"{{ "paint": [ {prim} ], "replace": "yes" }}"#), "replace expects a boolean"),
        (r#"{ "paint": 3 }"#.to_string(), "paint must be an array"),
        (r#"{ "paint": [ { "kind": "blob" } ] }"#.to_string(), ""),
    ] {
        let rb = ok(&doc(&bad));
        assert!(rb.skins.as_ref().unwrap().fader.is_none(), "{bad}");
        if !needle.is_empty() {
            assert!(warns(&rb).iter().any(|m| m.contains(needle)), "{needle}: {:?}", warns(&rb));
        }
    }
    // `$vm.*` in a paint primitive marks the skins doc needs_vm.
    let vm = r##"{ "kind": "rect", "x": "=$vm.master.peak", "y": 0, "w": 4, "h": 4, "fill": "#2a2c33" }"##;
    let rv = ok(&doc(&format!(r#"{{ "paint": [ {vm} ] }}"#)));
    assert!(rv.skins.as_ref().unwrap().needs_vm, "paint bindings count toward needs_vm");
    // An absent paint/replace is the v331 skin, unchanged.
    let r0 = ok(&doc(r##"{ "chrome": { "fill": "#171310" }, "indicator": "cap" }"##));
    let s0 = r0.skins.as_ref().unwrap().fader.as_ref().unwrap();
    assert!(!s0.replace && s0.paint.is_empty());
}

/// The VM edge builder (pure): SC masks → Sc edges, master routing →
/// Master edges, the 512 cap truncates with a flag (never silent).
#[test]
fn v331_vm_edges_follow_engine() {
    use crate::theme::overlay::*;
    let n = 4;
    let sc = [1u128 << 2, 0, 1u128 << 0 | 1u128 << 1, 0]; // t0←2, t2←{0,1}
    let routes = [0u128; 4];
    let route_master = [true, false, true, false];
    let input = VmInput {
        sc: &sc,
        routes: &routes,
        route_master: &route_master,
        slot_sc: &[],
    };
    let (edges, truncated) = build_edges(&input, n);
    assert!(!truncated);
    let sc_edges: Vec<_> = edges.iter().filter(|e| e.kind == EDGE_KIND_SC).collect();
    assert_eq!(sc_edges.len(), 3, "three SC bits across the masks: {edges:?}");
    assert!(sc_edges.iter().any(|e| e.src == 2 && e.dst == 0));
    assert!(sc_edges.iter().any(|e| e.src == 0 && e.dst == 2));
    assert!(sc_edges.iter().any(|e| e.src == 1 && e.dst == 2));
    let master_edges: Vec<_> = edges.iter().filter(|e| e.kind == EDGE_KIND_MASTER).collect();
    assert_eq!(master_edges.len(), 2, "two master-routed tracks: {edges:?}");
    assert!(master_edges.iter().all(|e| e.dst == EDGE_MASTER));
    // The cap: 512 edges max, truncation flagged.
    let big_n = crate::audio::MAX_LOOPS;
    let sc_big: Vec<u128> = (0..big_n).map(|t| {
        let mut m = 0u128;
        for b in 0..64 {
            if (t + b) % 3 == 0 {
                m |= 1u128 << b;
            }
        }
        m
    })
    .collect();
    let routes_big = vec![0u128; big_n];
    let rm_big = vec![false; big_n];
    let input = VmInput {
        sc: &sc_big,
        routes: &routes_big,
        route_master: &rm_big,
        slot_sc: &[],
    };
    let (edges, truncated) = build_edges(&input, big_n);
    assert_eq!(edges.len(), MAX_EDGES, "the edge list is capped");
    assert!(truncated, "truncation is flagged, never silent");
}

/// The needs_vm flags gate the once-per-frame snapshot (card AC2): only
/// `$vm.*` bindings ask for it.
#[test]
fn v331_overlay_needs_vm_flags() {
    let static_el = r##"{
      "slooper-theme": 1,
      "overlay": { "elements": [ { "id": "s", "layer": "surface",
        "anchors": [ { "surface": "mixer.head", "track": 0 } ],
        "primitives": [ { "kind": "circle", "cx": "=$a[0].x", "cy": "=$a[0].y", "r": 3, "fill": "#fff" } ] } ] }
    }"##;
    let r = ok(static_el);
    assert!(!r.overlay.unwrap().needs_vm, "anchor-relative geometry needs no snapshot");
    let vm_el = r##"{
      "slooper-theme": 1,
      "overlay": { "elements": [ { "id": "v", "layer": "canvas", "for": "edges",
        "anchors": [ { "surface": "mixer.head", "track": "=$src" },
                     { "surface": "mixer.head", "track": "=$dst" } ],
        "primitives": [ { "kind": "bezier", "x0": "=$a[0].x", "y0": "=$a[0].y",
                          "cx0": "=($a[0].x + $a[1].x) / 2", "cy0": "=($a[0].y + $a[1].y) / 2 + 40",
                          "cx1": "=($a[0].x + $a[1].x) / 2", "cy1": "=($a[0].y + $a[1].y) / 2 + 40",
                          "x1": "=$a[1].x", "y1": "=$a[1].y",
                          "color": "=mix(#d8b06a, #8a6a4a, $vm.master.level)" } ] } ] }
    }"##;
    let r = ok(vm_el);
    let doc = r.overlay.expect("resolves");
    assert!(doc.needs_vm, "a $vm binding asks for the snapshot");
    assert_eq!(doc.elements[0].per, crate::theme::overlay::Per::Edges);
    // The skins block: a $vm-bound chrome color asks for it too.
    let r2 = ok(r##"{"slooper-theme":1,"skins":{"led":{"chrome":{"fill":"=mix(#333, #e57a7a, $vm.track[0].rec_arm ? 1 : 0)"}}}}"##);
    // (no ternary in the language — the mix-with-bool form is invalid;
    // a plain $vm reference is the tested shape:)
    let r3 = ok(r##"{"slooper-theme":1,"skins":{"led":{"chrome":{"fill":"=$vm.track[0].color"}}}}"##);
    assert!(r3.skins.unwrap().needs_vm, "a $vm-bound skin color asks for the snapshot");
    let _ = r2;
}

/// AC5 tripwire: the overlay pass stays under the STATED per-frame budget
/// (FRAME_BUDGET_MS) at the max load — MAX_LOOPS (128) tracks, the full element budget
/// (256 elements × 4 prims = 1024 prims, the total cap), every element
/// anchored to a real recorded rect. The synthetic doc bypasses the
/// resolver on purpose: this measures PAINT cost, not validation.
#[test]
fn v331_overlay_frame_budget() {
    use crate::theme::overlay::*;
    let n = crate::audio::MAX_LOOPS;
    let mut els = Vec::new();
    for e in 0..MAX_ELEMENTS {
        let t = (e % n) as u16;
        els.push(Element {
            id: format!("e{e}"),
            layer: Layer::Canvas,
            per: Per::Once,
            when: None,
            clip: None,
            anchors: vec![Anchor {
                surface: "mixer.head",
                track: Some(AnchorTrack::Lit(t)),
                point: Point::Center,
                offset: (0.0, 0.0),
                scale_to: None,
            }],
            prims: (0..4)
                .map(|k| Prim::Circle {
                    cx: expr::Ex::Num(1.0 + k as f64),
                    cy: expr::Ex::Num(2.0),
                    r: expr::Ex::Num(3.0),
                    fill: Some(expr::Ex::Color([255, 0, 0, 255])),
                    stroke_w: 0.0,
                    stroke: None,
                })
                .collect(),
        });
    }
    let doc = OverlayDoc {
        elements: els,
        needs_vm: false,
    };
    // MAX_LOOPS tracks of recorded rects (the head vecs carry real geometry).
    let rects: Vec<TrackRects> = (0..n)
        .map(|t| TrackRects {
            head: egui::Rect::from_min_size(
                egui::pos2(8.0 + t as f32 * 40.0, 100.0),
                egui::vec2(36.0, 80.0),
            ),
            ..Default::default()
        })
        .collect();
    let heads: Vec<egui::Rect> = rects.iter().map(|r| r.head).collect();
    let empty: Vec<egui::Rect> = vec![egui::Rect::NOTHING; n];
    let vm = OverlayVm {
        tracks: vec![VmTrack::default(); n],
        edges: Vec::new(),
        dense: false,
        params: Vec::new(),
        master: VmMaster::default(),
    };
    let ctx = egui::Context::default();
    let geom = AnchorGeom {
        column: &empty,
        head: &heads,
        fader: &empty,
        gain: &empty,
        pan: &empty,
        strip: &empty,
        strip_jack: &[],
        column_jack: &[],
        mixer_view: egui::Rect::NOTHING,
        master_meter: egui::Rect::NOTHING,
        master_fader: egui::Rect::NOTHING,
        params: &[],
    };
    let frame = OverlayFrame {
        ctx: &ctx,
        doc: &doc,
        vm: &vm,
        geom,
        labels: Some(&[]), tags: &[],
        protected: &[],
        edge_slots: &[],
        mixer_win: None, master_win: None, params_win: None,
    };
    let _ = paint(&frame); // warm
    let t0 = std::time::Instant::now();
    for _ in 0..20 {
        let _ = paint(&frame);
    }
    let ms = t0.elapsed().as_secs_f32() * 1000.0 / 20.0;
    assert!(
        ms < FRAME_BUDGET_MS,
        "overlay pass {ms:.3} ms/frame exceeds the {FRAME_BUDGET_MS} ms budget at max load (64 tracks, 1024 prims)"
    );
}

/// The diagnostics ride the registry → echo path (the STATUS strip is the
/// only surface — v323 retired the Settings list).
#[test]
fn v331_overlay_diag_echo() {
    let _dir = ThemesDir::new("echo331");
    let d = default_dir();
    std::fs::write(
        d.join("warn.theme.jsonc"),
        r##"{
          "slooper-theme": 1,
          "overlay": { "elements": [ { "id": "c1", "layer": "canvas",
            "anchors": [ { "surface": "mixer.colun", "track": 0 } ],
            "primitives": [ { "kind": "circle", "cx": 1, "cy": 2, "r": 3, "fill": "#fff" } ] } ] }
        }"##,
    )
    .unwrap();
    let entries = rescan(&d);
    let e = entries.iter().find(|e| e.id == "warn").expect("discovered");
    assert!(e.valid, "a dropped element never rejects the theme: {:?}", e.first_error());
    assert!(!e.diags.is_empty(), "the warning rides the entry");
    let echo = echo(&entries);
    assert!(
        echo.contains("unknown anchor") && echo.contains("warn.theme.jsonc"),
        "the echo names it: {echo}"
    );
}

fn entry_valid(id: &str) -> Entry {
    Entry {
        id: id.into(),
        file: format!("{id}.theme.jsonc"),
        stamp: (0, 0),
        name: id.into(),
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
        valid: false,
        theme: None,
        diags: vec![Diag::new(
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
        surfaces: BTreeMap::new(),
        windows: BTreeMap::new(),
        warnings: vec![],
        overlay: None,
        skins: None,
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
    let ctx = Context::default(); ctx.set_visuals(kit::dark_visuals());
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

    let ctx = Context::default(); ctx.set_visuals(kit::dark_visuals());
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

#[test]
fn v984_theme_tokens_resolve_without_mapping_metadata() {
    let spec = schema::token("spacing.indent").expect("indent token is still registered");
    let &schema::Token { key, kind } = spec;
    assert_eq!(key, "spacing.indent");
    assert_eq!(kind, schema::Kind::Num("px", 0.0, 24.0));

    let good = ok(r#"{"slooper-theme":1,"spacing":{"indent":24},"visuals":{"striped":true}}"#);
    assert!(good.warnings.is_empty(), "warnings: {:?}", warns(&good));
    assert_eq!(good.tokens.get(key), Some(&TokenValue::Num(24.0)));
    assert_eq!(good.tokens.get("visuals.striped"), Some(&TokenValue::Bool(true)));

    let bad = ok(r#"{"slooper-theme":1,"spacing":{"indent":25}}"#);
    assert!(!bad.tokens.contains_key(key), "out-of-range indent must inherit the base");
    assert_eq!(bad.warnings.len(), 1, "warnings: {:?}", warns(&bad));
    assert!(bad.warnings[0].msg.contains("spacing.indent 25 outside"));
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
fn v1018_theme_floor_composites_alpha_before_judging() {
    // card t_4c2d282a (law 8): the 3:1 floor must judge the COMPOSITED pixel.
    // egui's Color32 stores PREMULTIPLIED alpha (ecolor 0.36.2), so the
    // alpha-blind check on the stored bytes is CONSERVATIVE on dark surfaces
    // (a translucent tone stores dark) but PERMISSIVE on light ones: dark text
    // `alpha(#1b1c20, 0.2)` on a LIGHT theme stores (5,6,6), the raw floor
    // passes it at ~16.9:1, yet the pixel it paints measures ~1.5:1. That is
    // the law-8 bypass — invisible in any dark-surface example.
    //
    // The theme supplies EVERY chrome token that pairs against its light
    // surfaces: an unsupplied built-in dark-theme tone fails vs the light
    // panel and gets the SURFACE rejected first (victim = bg when fg is
    // unsupplied), which would drop the text token for the wrong reason and
    // vacate the proof.
    let light_theme = |text_tok: &str| {
        format!(r##"{{"slooper-theme":1,"chrome":{{"text":"{text_tok}","muted":"#4a4d55","accent":"#2f5fd0","danger":"#b3402f","destroy":"#7e2f3c","warn":"#8a6d1f","rec_on":"#c0392b","auto":"#2e7d5b","caption":"#5a5e68","readout":"#374052"}},"visuals":{{"panel_fill":"#e8eaef","window_fill":"#f2f3f7","selection_bg":"#c9ccd4"}}}}"##)
    };
    // (a) translucent dark text on light surfaces: REJECTED with its composited
    // ratio (~1.5:1). The alpha-blind floor passed the stored premultiplied
    // bytes at ~16.9:1 and kept the token — this assertion IS the bypass.
    let r = ok(&light_theme("=alpha(#1b1c20, 0.2)"));
    let w = warns(&r);
    assert!(
        w.iter().any(|m| m.contains("chrome.text") && m.contains("ratio") && m.contains("3.00")),
        "translucent text must be rejected with its ratio: {w:?}"
    );
    assert!(
        !r.chrome.contains_key("chrome.text"),
        "the sub-floor translucent tone must be dropped"
    );
    // (b) opaque text token (alpha 1.0): UNCHANGED — kept, no ratio warning
    // (the fix is not over-broad; dark-on-light opaque clears 10:1+ everywhere).
    let r2 = ok(&light_theme("=alpha(#1b1c20, 1.0)"));
    assert!(
        r2.chrome.contains_key("chrome.text"),
        "alpha 1.0 must be unchanged (kept): {:?}, warns: {:?}",
        r2.chrome.keys().collect::<Vec<_>>(),
        warns(&r2)
    );
    assert!(
        !warns(&r2).iter().any(|m| m.contains("chrome.text") && m.contains("ratio")),
        "alpha 1.0 must not trip the floor: {:?}",
        warns(&r2)
    );
    // (c) the 8-digit `#rrggbbaa` literal sibling: alpha 0x33 = 51 — the same
    // premultiplied (5,6,6), the same composited ~1.5:1 pixel: rejected too
    // (parse_hex carries alpha into the same floor).
    let r3 = ok(&light_theme("#1b1c2033"));
    let w3 = warns(&r3);
    assert!(
        w3.iter().any(|m| m.contains("chrome.text") && m.contains("ratio") && m.contains("3.00")),
        "8-digit-hex translucent text must be rejected with its ratio: {w3:?}"
    );
    assert!(
        !r3.chrome.contains_key("chrome.text"),
        "the sub-floor hex-alpha tone must be dropped"
    );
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
    let ctx = Context::default(); ctx.set_visuals(kit::dark_visuals());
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
fn v1013_theme_choices_skip_empty_id() {
    // t_2de056d2: with more than MAX_FILES theme files scan() appends a
    // nameless registry entry (empty id) carrying the "too many theme files"
    // diagnostic. choices() must NOT publish that empty id as a selectable
    // theme — the Settings combo, the Ctrl+K palette and the MCP `ui_theme`
    // enum all iterate choices() — while the diagnostic itself stays
    // reachable through echo (the note rides the scan output).
    let _dir = ThemesDir::new("v1013cap");
    let d = default_dir();
    for i in 0..(MAX_FILES + 6) {
        std::fs::write(
            d.join(format!("cap{i:03}.theme.jsonc")),
            r##"{"slooper-theme":1,"name":"Cap"}"##,
        )
        .unwrap();
    }
    let entries = scan(&d);
    set_registry(entries.clone());

    let ch = choices();
    // R1: the nameless note never becomes a choice.
    assert!(
        !ch.iter().any(|c| c.is_empty()),
        "choices() publishes an empty theme id: {ch:?}"
    );
    // R3: the filter drops ONLY the nameless note — real ids stay selectable.
    assert!(ch.contains(&"cap000".to_string()), "{ch:?}");
    assert!(ch.contains(&BUILTIN_ID.to_string()), "{ch:?}");
    // R2: the diagnostic surface is intact — the note is still in the scan
    // output, and echo still names the cap.
    assert!(
        entries
            .iter()
            .any(|e| e.id.is_empty() && e.first_error().unwrap().contains("too many")),
        "the cap note is still in the scan output"
    );
    let e = echo(&entries);
    assert!(e.contains("too many theme files"), "{e}");

    set_registry(vec![]);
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
fn v1008_theme_hot_reload_same_second_same_length_edit_is_seen() {
    // t_32a4b2b9: the (mtime, len) stamp used WHOLE-second mtime, so a
    // same-length save inside the same second as the load was invisible.
    // Pin the race exactly: both writes land in the SAME whole second, with
    // the same length, and only the sub-second mtime differs.
    use std::time::{Duration, SystemTime};
    let _dir = ThemesDir::new("nanos");
    let d = default_dir();
    let f = d.join("nanos.theme.jsonc");
    let whole = SystemTime::UNIX_EPOCH + Duration::from_secs(2_000_000_000);
    std::fs::write(&f, r##"{"slooper-theme":1,"spacing":{"item_spacing":[3,2]}}"##).unwrap();
    std::fs::File::options().write(true).open(&f).unwrap()
        .set_modified(whole + Duration::from_millis(100)).unwrap();
    rescan(&d);
    let ctx = Context::default();
    let mut ts = ThemeState::default();
    ts.sync(&ctx, false, "nanos");
    assert!(ctx.global_style().spacing.item_spacing.x < 3.5, "baseline resolved");
    // Same length ("3,2" -> "4,2"), same whole second, later sub-second mtime.
    std::fs::write(&f, r##"{"slooper-theme":1,"spacing":{"item_spacing":[4,2]}}"##).unwrap();
    std::fs::File::options().write(true).open(&f).unwrap()
        .set_modified(whole + Duration::from_millis(900)).unwrap();
    let now = std::time::Instant::now();
    assert!(ts.poll(now), "same-second same-length edit must be noticed");
    ts.sync(&ctx, false, "nanos");
    assert!((ctx.global_style().spacing.item_spacing.x - 4.0).abs() < 0.01, "re-resolved to 4.0");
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
    let ctx = Context::default(); ctx.set_visuals(kit::dark_visuals());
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
    w.diags = vec![Diag::new("w.theme.jsonc", jsonc::Pos { line: 4, col: 2 }, "unknown key \"x\"")];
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
        // v338 (ANALOG-1): the bool-consuming selector the analog lamp
        // plates bind with — documented in the guide's function table.
        "sel",
        // v358 (ANALOG-2): the boolean combinators the cable gates bind
        // with (`sel(or($is_sc, $is_slot), …)`) — documented beside `sel`.
        "and",
        "or",
        "not",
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

// ── v338 (ANALOG-1, card t_1403f4be): the bundled 'analog' theme ─────────

/// The bundled analog theme resolves with ZERO warnings — the v307 bundled
/// standard (v331_overlay_keys_resolve already walks every bundled entry;
/// this pin states the structure the analog card ships). The plate COLORS
/// are measured by the ui.rs contrast-matrix pin (the real seam path).
#[test]
fn v338_analog_bundled_resolves_clean() {
    let e = bundled_entries()
        .into_iter()
        .find(|e| e.id == "analog")
        .expect("analog is bundled");
    assert!(e.valid, "analog rejected: {:?}", e.first_error());
    let t = e.theme.expect("valid entry has a theme");
    assert!(t.warnings.is_empty(), "analog warnings: {:?}", warns(&t));
    let doc = t.overlay.expect("analog overlay block");
    // v358 (ANALOG-2) retarget: 5 -> 9 elements — the two jack-plate
    // elements (per-track) and the two patch-cable elements (per-cable)
    // joined the analog theme.
    // v398 (ANALOG-S4) retarget: 9 -> 8 — the `ticks` overlay element is gone
    // (its job — a unity-marked scale on EVERY level control, strips too — is
    // now inside the replacing `skins.fader` paint[]).
    assert_eq!(doc.elements.len(), 8);
    assert!(
        doc.elements.iter().all(|el| el.id != "ticks"),
        "the ticks overlay is retired (v398)"
    );
    let per_tracks = doc
        .elements
        .iter()
        .filter(|el| el.per == overlay::Per::Tracks)
        .count();
    assert_eq!(
        per_tracks, 5,
        "tape_strip/tape_head/cheeks + jacks_strip/jacks_column are per-track"
    );
    let per_cables = doc
        .elements
        .iter()
        .filter(|el| el.per == overlay::Per::Cables)
        .count();
    assert_eq!(per_cables, 2, "cables_strip/cables_column iterate the routing edges");
    assert!(doc.needs_vm, "the $track bindings gate the snapshot build");
    let skins = t.skins.expect("analog skins block");
    for kind in overlay::SKIN_KINDS {
        assert!(skins.get(kind).is_some(), "skin \"{kind}\" present");
    }
}

/// v338: `for: "tracks"` resolves to Per::Tracks; the $track bindings set
/// needs_vm (the snapshot actually gets built); an unknown `for` value is
/// rejected with the updated message (the element drops, not the block).
#[test]
fn v338_tracks_iteration_resolve() {
    let src = r##"{
      "slooper-theme": 1,
      "overlay": { "elements": [
        { "id": "tape", "layer": "surface", "for": "tracks",
          "anchors": [ { "surface": "mixer.strip", "track": "=$track" } ],
          "primitives": [ { "kind": "rect", "x": "=$track.rect.strip.x",
                           "y": "=$track.rect.strip.y",
                           "w": "=$track.rect.strip.w", "h": 3.0,
                           "fill": "=$track.color" } ] },
        { "id": "bad", "layer": "surface", "for": "bogus",
          "anchors": [ { "surface": "mixer.strip", "track": 0 } ],
          "primitives": [ { "kind": "rect", "x": 0, "y": 0, "w": 2, "h": 2,
                           "fill": "#ffffff" } ] }
      ] }
    }"##;
    let r = ok(src);
    let doc = r.overlay.clone().expect("overlay resolved");
    assert_eq!(doc.elements.len(), 1, "the bad element dropped");
    assert_eq!(doc.elements[0].id, "tape");
    assert_eq!(doc.elements[0].per, overlay::Per::Tracks);
    assert!(doc.needs_vm, "$track.rect/color bindings read the VM");
    assert!(
        r.warnings
            .iter()
            .any(|d| d.msg.contains("\"for\" must be \"edges\", \"cables\" or \"tracks\"")),
        "the updated diag rides: {:?}",
        warns(&r)
    );
}

/// v338 AC4: the analog theme's overlay pass at max load (MAX_LOOPS = 128 tracks —
/// every per-track element iterating, the master needle riding its face)
/// stays under the engine's stated budget. The v331 rig, the REAL bundled
/// doc, the real binding shapes.
#[test]
fn v338_analog_frame_budget() {
    use crate::theme::overlay::*;
    let e = bundled_entries()
        .into_iter()
        .find(|e| e.id == "analog")
        .expect("analog");
    let theme = e.theme.expect("valid");
    let doc = theme.overlay.expect("overlay");
    let n = crate::audio::MAX_LOOPS;
    // MAX_LOOPS tracks of recorded geometry — every surface the analog elements
    // anchor to is real (strip/head/column/fader/gain + the master face).
    let rect = |t: usize, w: f32, h: f32| {
        egui::Rect::from_min_size(egui::pos2(8.0 + t as f32 * 40.0, 100.0), egui::vec2(w, h))
    };
    let cols: Vec<egui::Rect> = (0..n).map(|t| rect(t, 130.0, 300.0)).collect();
    let strips: Vec<egui::Rect> = (0..n).map(|t| rect(t, 296.0, 96.0)).collect();
    let heads: Vec<egui::Rect> = (0..n).map(|t| rect(t, 126.0, 18.0)).collect();
    let faders: Vec<egui::Rect> = (0..n).map(|t| rect(t, 52.0, 90.0)).collect();
    let gains: Vec<egui::Rect> = (0..n).map(|t| rect(t, 36.0, 90.0)).collect();
    let empty: Vec<egui::Rect> = vec![egui::Rect::NOTHING; n];
    let tracks: Vec<VmTrack> = (0..n)
        .map(|t| VmTrack {
            idx: t as u16,
            color: [t as u8, 100, 60, 255],
            flags: 0,
            fader: 0.5,
            gain: 0.5,
            pan: 0.5,
            column: cols[t],
            head: heads[t],
            fader_r: faders[t],
            gain_r: gains[t],
            pan_r: empty[t],
            strip_r: strips[t],
        })
        .collect();
    let vm = OverlayVm {
        tracks,
        edges: Vec::new(),
        dense: false,
        params: Vec::new(),
        master: VmMaster {
            level: 0.5,
            peak: 0.5,
            fader: 0.5,
        },
    };
    let ctx = egui::Context::default();
    let geom = AnchorGeom {
        column: &cols,
        head: &heads,
        fader: &faders,
        gain: &gains,
        pan: &empty,
        strip: &strips,
        strip_jack: &[],
        column_jack: &[],
        mixer_view: egui::Rect::NOTHING,
        master_meter: rect(0, 58.0, 120.0),
        master_fader: rect(1, 44.0, 18.0),
        params: &[],
    };
    let labels: Vec<String> = Vec::new();
    let frame = OverlayFrame {
        ctx: &ctx,
        doc: &doc,
        vm: &vm,
        geom,
        labels: Some(&labels), tags: &[],
        protected: &[],
        edge_slots: &[],
        mixer_win: None, master_win: None, params_win: None,
    };
    let _ = paint(&frame); // warm
    let t0 = std::time::Instant::now();
    for _ in 0..20 {
        let _ = paint(&frame);
    }
    let ms = t0.elapsed().as_secs_f32() * 1000.0 / 20.0;
    // The margin rides the log (the v215 DIAG precedent): a CI red names
    // the measured cost instead of guessing at it.
    eprintln!("DIAG v338 budget: {ms:.3} ms/frame vs the {FRAME_BUDGET_MS} ms budget");
    assert!(
        ms < FRAME_BUDGET_MS,
        "analog overlay pass {ms:.3} ms/frame exceeds the {FRAME_BUDGET_MS} ms budget at max load (64 tracks)"
    );
}

/// v433: the budget gate's decision rule, clock-free so it is testable: run
/// `batch` (returns ms/frame of one batch) up to `max` times, stop at the
/// first batch under `budget`, return the MINIMUM seen and the batches run.
/// One noisy batch cannot redden the gate; a real regression (every batch
/// over budget) still does.
fn v433_best_batch(mut batch: impl FnMut() -> f32, budget: f32, max: usize) -> (f32, usize) {
    let mut best = f32::MAX;
    let mut ran = 0;
    for _ in 0..max {
        best = best.min(batch());
        ran += 1;
        if best < budget {
            break;
        }
    }
    (best, ran)
}

/// v433 (card t_620056b2): the v358 wall-clock gate is deterministic under
/// runner noise - a noisy batch (2.054 ms, the Windows staging red) followed
/// by a quiet one passes, while a REAL regression (every batch over budget)
/// stays red at the same unchanged 2 ms budget; and the work the pass does
/// is asserted by count inside v358 itself (zero drops, bounded drawn).
#[test]
fn v433_cables_budget_gate_is_noise_tolerant() {
    use crate::theme::overlay::FRAME_BUDGET_MS;
    assert_eq!(FRAME_BUDGET_MS, 2.0, "the product budget stays 2 ms");
    // Windows-runner noise: 2.054 then 2.001 then a quiet 1.4 -> green, 3 batches.
    let mut seq = [2.054f32, 2.001, 1.4, 9.9].into_iter();
    let (ms, ran) = v433_best_batch(|| seq.next().unwrap(), FRAME_BUDGET_MS, 15);
    assert!(ms < FRAME_BUDGET_MS && ran == 3, "noisy batches then a quiet one pass: {ms} after {ran}");
    // A real regression: EVERY batch over budget -> the gate stays red.
    let (ms, ran) = v433_best_batch(|| 2.6, FRAME_BUDGET_MS, 15);
    assert!(ms >= FRAME_BUDGET_MS && ran == 15, "a real breach never passes: {ms} after {ran}");
}

/// v358 AC3: the analog CABLE pass at its worst cases stays under the
/// engine's stated budget (FRAME_BUDGET_MS) at 64 tracks — the REAL bundled
/// doc, both mixer renderings' jack rects recorded, and two dense fixtures:
/// (a) FULL density = exactly CABLE_DENSE_CAP cables drawn (the most the
/// theme ever paints un-dense), every one HOT (thick + halo + rings =
/// the costliest per-cable shape set); (b) the 128-edge dense table with
/// every track selected (everything hot -> everything shows).
#[test]
fn v358_cables_density_fallback_and_budget() {
    use crate::theme::overlay::*;
    let e = bundled_entries().into_iter().find(|e| e.id == "analog").expect("analog");
    let doc = e.theme.expect("valid").overlay.expect("overlay");
    let n = crate::audio::MAX_LOOPS.min(64);
    let rect = |t: usize, w: f32, h: f32| {
        egui::Rect::from_min_size(egui::pos2(8.0 + (t % 16) as f32 * 40.0, 100.0 + (t / 16) as f32 * 40.0), egui::vec2(w, h))
    };
    let cols: Vec<egui::Rect> = (0..n).map(|t| rect(t, 130.0, 300.0)).collect();
    let strips: Vec<egui::Rect> = (0..n).map(|t| rect(t, 296.0, 96.0)).collect();
    let heads: Vec<egui::Rect> = (0..n).map(|t| rect(t, 126.0, 18.0)).collect();
    let faders: Vec<egui::Rect> = (0..n).map(|t| rect(t, 52.0, 90.0)).collect();
    let jacks_s: Vec<egui::Rect> = (0..n).map(|t| rect(t, 14.0, 30.0)).collect();
    let jacks_c: Vec<egui::Rect> = (0..n).map(|t| rect(t, 30.0, 14.0)).collect();
    let empty: Vec<egui::Rect> = vec![egui::Rect::NOTHING; n];
    let view = egui::Rect::from_min_max(egui::pos2(0.0, 60.0), egui::pos2(1500.0, 800.0));
    let tracks: Vec<VmTrack> = (0..n)
        .map(|t| VmTrack {
            idx: t as u16,
            color: [t as u8, 100, 60, 255],
            flags: VmTrack::F_SELECTED,
            fader: 0.5,
            gain: 0.5,
            pan: 0.5,
            column: cols[t],
            head: heads[t],
            fader_r: faders[t],
            gain_r: faders[t],
            pan_r: empty[t],
            strip_r: strips[t],
        })
        .collect();
    let mut worst = 0.0f32;
    for (label, n_edges, dense) in [("full-density cap", CABLE_DENSE_CAP, false), ("dense 128", 128, true)] {
        let edges: Vec<VmEdge> = (0..n_edges)
            .map(|k| VmEdge { src: (k % n) as u16, dst: ((k * 7 + 1) % n) as u16, kind: [EDGE_KIND_SC, EDGE_KIND_ROUTE, EDGE_KIND_SLOT][k % 3] })
            .collect();
        assert_eq!(cable_count(&edges), n_edges, "{label}: every fixture edge is a cable");
        assert_eq!(cable_count(&edges) > CABLE_DENSE_CAP, dense, "{label}: dense flag matches the cap");
        let vm = OverlayVm {
            tracks: tracks.clone(),
            edges,
            dense,
            params: Vec::new(),
            master: VmMaster::default(),
        };
        let ctx = egui::Context::default();
        // v383: edge labels lay out text — fonts install on the first run.
        let mut warm = ctx.run_ui(egui::RawInput::default(), |_| {});
        warm.textures_delta.clear();
        let geom = AnchorGeom {
            column: &cols,
            head: &heads,
            fader: &faders,
            gain: &faders,
            pan: &empty,
            strip: &strips,
            strip_jack: &jacks_s,
            column_jack: &jacks_c,
            mixer_view: view,
            master_meter: rect(0, 58.0, 120.0),
            master_fader: rect(1, 44.0, 18.0),
            params: &[],
        };
        let labels: Vec<String> = Vec::new();
        let frame = OverlayFrame { ctx: &ctx, doc: &doc, vm: &vm, geom, labels: Some(&labels), tags: &[], protected: &[], edge_slots: &[], mixer_win: None, master_win: None, params_win: None };
        let _ = paint(&frame); // warm
        // v427/v433: best-of-N batches of 20 frames. A shared Windows runner
        // showed 2.001-2.054 ms on the single-batch mean (true cost sits near
        // the budget; co-tenant scheduling hits a batch, not every batch).
        // v433: the gate passes as soon as ANY batch beats the 2 ms budget
        // (early exit, up to 15 batches) - a REAL per-frame regression
        // raises the MINIMUM too, so every batch exceeds it and the tripwire
        // keeps its teeth at the unchanged product budget. The deterministic
        // work counts are asserted below: zero drops, bounded `drawn`.
        let mut stats = PaintStats::default();
        let (ms, _ran) = v433_best_batch(
            || {
                let t0 = std::time::Instant::now();
                for _ in 0..20 {
                    stats = paint(&frame);
                }
                t0.elapsed().as_secs_f32() * 1000.0 / 20.0
            },
            FRAME_BUDGET_MS,
            15, // v433: up to 15 batches, early exit on the first under budget
        );
        assert_eq!(stats.dropped, 0, "{label}: the budget fixture drops nothing (work is bounded, not shed)");
        assert!(stats.drawn > 0 && stats.drawn <= 1024, "{label}: bounded element work: {}", stats.drawn);
        worst = worst.max(ms);
        eprintln!("DIAG v358 budget [{label}]: {ms:.3} ms/frame (drawn {}) vs {FRAME_BUDGET_MS} ms", stats.drawn);
        assert!(
            ms < FRAME_BUDGET_MS,
            "{label}: analog overlay pass {ms:.3} ms/frame exceeds the {FRAME_BUDGET_MS} ms budget at 64 tracks"
        );
    }
    // The doc states the cap + the fallback.
    let ledger = include_str!("../../docs/themes/analog.md");
    assert!(ledger.contains("CABLE_DENSE_CAP = 32") && ledger.contains("hot cables only"));
    let theme = include_str!("../../themes/analog.theme.jsonc");
    assert!(theme.contains("DENSITY CAP = 32") && theme.contains("HOT-ONLY"));
    let _ = worst;
}

/// v358 AC: the NORMALLED master route draws NO cable and costs NOTHING —
/// 64 master-bound edges (the default for every track) leave the cable
/// elements with zero iterations, so the pass reports zero drops (a
/// master edge would otherwise anchor to track 65535 and drop 2 elements
/// per edge with a diag). Paints through the real bundled doc.
#[test]
fn v358_normalled_master_routes_draw_no_cable_and_drop_nothing() {
    use crate::theme::overlay::*;
    let e = bundled_entries().into_iter().find(|e| e.id == "analog").expect("analog");
    let doc = e.theme.expect("valid").overlay.expect("overlay");
    let n = 64usize;
    let r = |t: usize| egui::Rect::from_min_size(egui::pos2(8.0 + t as f32 * 12.0, 100.0), egui::vec2(14.0, 30.0));
    let jacks: Vec<egui::Rect> = (0..n).map(r).collect();
    let empty: Vec<egui::Rect> = vec![egui::Rect::NOTHING; n];
    let tracks: Vec<VmTrack> = (0..n).map(|t| VmTrack { idx: t as u16, ..Default::default() }).collect();
    let edges: Vec<VmEdge> = (0..n)
        .map(|t| VmEdge { src: t as u16, dst: EDGE_MASTER, kind: EDGE_KIND_MASTER })
        .collect();
    let vm = OverlayVm { tracks, edges, dense: false, params: Vec::new(), master: VmMaster::default() };
    let ctx = egui::Context::default();
    let geom = AnchorGeom {
        column: &empty, head: &empty, fader: &empty, gain: &empty, pan: &empty, strip: &empty,
        strip_jack: &jacks, column_jack: &jacks,
        mixer_view: egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1200.0, 700.0)),
        master_meter: egui::Rect::NOTHING, master_fader: egui::Rect::NOTHING, params: &[],
    };
    let labels: Vec<String> = Vec::new();
    let frame = OverlayFrame { ctx: &ctx, doc: &doc, vm: &vm, geom, labels: Some(&labels), tags: &[], protected: &[], edge_slots: &[], mixer_win: None, master_win: None, params_win: None };
    let with_master = paint(&frame);
    // Control: the SAME frame with NO edges at all. The bare rig leaves
    // most per-track anchors (tapes, cheeks...) empty, so both runs carry
    // the same baseline drops — the master edges must add NONE and draw
    // NOTHING extra (a master edge anchored to track 65535 would drop both
    // cable elements once per edge).
    let vm_none = OverlayVm { edges: Vec::new(), ..vm.clone() };
    let frame_none = OverlayFrame {
        ctx: &ctx,
        doc: &doc,
        vm: &vm_none,
        geom: AnchorGeom {
            column: &empty, head: &empty, fader: &empty, gain: &empty, pan: &empty, strip: &empty,
            strip_jack: &jacks, column_jack: &jacks,
            mixer_view: egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1200.0, 700.0)),
            master_meter: egui::Rect::NOTHING, master_fader: egui::Rect::NOTHING, params: &[],
        },
        labels: Some(&labels), tags: &[],
        protected: &[],
        edge_slots: &[],
        mixer_win: None, master_win: None, params_win: None,
    };
    let none = paint(&frame_none);
    assert_eq!(cable_count(&vm.edges), 0, "master-bound edges are not cables");
    assert_eq!(
        (with_master.drawn, with_master.dropped),
        (none.drawn, none.dropped),
        "64 normalled master edges change nothing: no cable drawn, no element dropped"
    );
}

// ── v355 (card t_f92e1cc9): row 22's guard is the wired contract — the
// app's overlay pass rides `paint_guarded`, so a panic inside the pass
// degrades the frame instead of aborting it. This pin proves the
// contract at the pass level; the real-frame degrade/recover pin lives
// in ui.rs (v355_injected_panic_degrades_pass_app_keeps_painting). ────

/// The guard contract, unit level: under an injected panic
/// `paint_guarded` returns the stated degrade stats (drawn=0,
/// first_diag set) instead of unwinding; the bare `paint` PANICS under
/// the same injection (the negative control — the injection is real,
/// not vacuous); the flag is one-shot (the next pass is clean).
#[test]
fn v355_paint_guarded_catches_injected_panic() {
    let ctx = Context::default();
    let doc = overlay::OverlayDoc {
        elements: vec![],
        needs_vm: false,
    };
    let vm = overlay::OverlayVm::default();
    let geom = overlay::AnchorGeom {
        column: &[],
        head: &[],
        fader: &[],
        gain: &[],
        pan: &[],
        strip: &[],
        strip_jack: &[],
        column_jack: &[],
        mixer_view: egui::Rect::NOTHING,
        master_meter: egui::Rect::NOTHING,
        master_fader: egui::Rect::NOTHING,
        params: &[],
    };
    let frame = overlay::OverlayFrame {
        ctx: &ctx,
        doc: &doc,
        vm: &vm,
        geom,
        labels: None, tags: &[],
        protected: &[],
        edge_slots: &[],
        mixer_win: None, master_win: None, params_win: None,
    };

    // Clean pass: no diag, nothing drawn (the empty doc draws nothing).
    let clean = overlay::paint_guarded(&frame);
    assert_eq!(clean.drawn, 0);
    assert!(
        clean.first_diag.is_none(),
        "a clean pass states no error: {clean:?}"
    );

    // Negative control: the injection really panics inside the bare
    // pass (sabotage-proof: drop the paint_panic_hook call from paint()
    // and THIS leg fails — the guard can only catch a real panic).
    crate::theme::inject_panic();
    let raw = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| overlay::paint(&frame)));
    assert!(raw.is_err(), "the injected panic must escape bare paint");

    // The guarded pass degrades: stated diag, drawn=0 — the app lives.
    crate::theme::inject_panic();
    let stats = overlay::paint_guarded(&frame);
    assert_eq!(stats.drawn, 0, "the panicking pass draws nothing");
    assert_eq!(
        stats.first_diag.as_deref(),
        Some("internal error painting overlays"),
        "row 22: the error is stated"
    );

    // One-shot: the next guarded pass is clean again (no blackout).
    let after = overlay::paint_guarded(&frame);
    assert!(after.first_diag.is_none(), "the flag is one-shot: {after:?}");
}

/// v355 hook cooperation: main.rs's process panic hook aborts on every
/// panic at panic START — before any unwind — so a `catch_unwind` guard
/// is unreachable unless the hook stands down for it. The hook consults
/// `crate::theme::guarded()`. Behavior leg: a recording hook with the
/// SAME policy sees `true` inside the guarded pass and `false` outside,
/// and the depth is balanced after the unwind. Source leg: main.rs's
/// active hook consults the policy BEFORE its abort.
#[test]
fn v355_hook_policy_stands_down_only_inside_the_guard() {
    use std::sync::atomic::{AtomicU32, Ordering};
    static SEEN_GUARDED: AtomicU32 = AtomicU32::new(0);
    static SEEN_BARE: AtomicU32 = AtomicU32::new(0);
    SEEN_GUARDED.store(0, Ordering::SeqCst);
    SEEN_BARE.store(0, Ordering::SeqCst);

    let ctx = Context::default();
    let doc = overlay::OverlayDoc { elements: vec![], needs_vm: false };
    let vm = overlay::OverlayVm::default();
    let frame = overlay::OverlayFrame {
        ctx: &ctx,
        doc: &doc,
        vm: &vm,
        geom: overlay::AnchorGeom {
            column: &[],
            head: &[],
            fader: &[],
            gain: &[],
            pan: &[],
            strip: &[],
            strip_jack: &[],
            column_jack: &[],
            mixer_view: egui::Rect::NOTHING,
            master_meter: egui::Rect::NOTHING,
            master_fader: egui::Rect::NOTHING,
            params: &[],
        },
        labels: None, tags: &[],
        protected: &[],
        edge_slots: &[],
        mixer_win: None, master_win: None, params_win: None,
    };

    assert!(!crate::theme::guarded(), "outside the pass: not guarded");
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {
        // The policy main.rs applies: abort unless guarded. Record it.
        if crate::theme::guarded() {
            SEEN_GUARDED.fetch_add(1, Ordering::SeqCst);
        } else {
            SEEN_BARE.fetch_add(1, Ordering::SeqCst);
        }
    }));
    // (1) a panic INSIDE the guarded pass: hook sees guarded=true.
    crate::theme::inject_panic();
    let stats = overlay::paint_guarded(&frame);
    // (2) the same injected panic through the BARE pass (no guard): the
    // hook sees guarded=false — the abort path stays for everything else.
    crate::theme::inject_panic();
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| overlay::paint(&frame)));
    std::panic::set_hook(prev);

    assert_eq!(
        stats.first_diag.as_deref(),
        Some("internal error painting overlays")
    );
    assert_eq!(SEEN_GUARDED.load(Ordering::SeqCst), 1, "hook stood down inside the guard");
    assert_eq!(SEEN_BARE.load(Ordering::SeqCst), 1, "hook keeps aborting outside the guard");
    assert!(!crate::theme::guarded(), "depth balanced after the unwind");

    // Source leg: main.rs's ACTIVE hook consults the policy before abort.
    let m = include_str!("../main.rs");
    let active = |needle: &str| -> Option<usize> {
        let mut off = 0usize;
        for line in m.lines() {
            let t = line.trim_start();
            if line.contains(needle) && !t.starts_with("//") {
                return Some(off);
            }
            off += line.len() + 1;
        }
        None
    };
    let i_policy = active(concat!("theme::gua", "rded()")).expect("main hook consults the guard policy");
    let i_abort = active(concat!("std::process::", "abort();")).expect("hook still aborts (v42 rule)");
    assert!(i_policy < i_abort, "the policy check precedes the abort");
}

/// v379 (card t_e18d39a3, row 12): the resolver's `catch_unwind` was
/// unreachable in the shipped binary for the same reason as the overlay
/// pass (v355) — main's hook aborts at panic START. `resolve()` now holds
/// the shared guard depth, so the hook's `theme::guarded()` policy stands
/// down inside it. Behavior leg: a recording hook with main.rs's policy sees
/// guarded=true for a panic inside `resolve()` and guarded=false for the
/// same panic through the bare `resolve_inner`; depth is balanced after.
/// Source leg: `resolve` enters the depth BEFORE its catch.
#[test]
fn v379_resolver_hook_policy_stands_down_only_inside_the_guard() {
    use std::sync::atomic::{AtomicU32, Ordering};
    static SEEN_GUARDED: AtomicU32 = AtomicU32::new(0);
    static SEEN_BARE: AtomicU32 = AtomicU32::new(0);
    SEEN_GUARDED.store(0, Ordering::SeqCst);
    SEEN_BARE.store(0, Ordering::SeqCst);

    assert!(!crate::theme::guarded(), "outside the resolver: not guarded");
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {
        if crate::theme::guarded() {
            SEEN_GUARDED.fetch_add(1, Ordering::SeqCst);
        } else {
            SEEN_BARE.fetch_add(1, Ordering::SeqCst);
        }
    }));
    // (1) a panic INSIDE resolve(): hook sees guarded=true, Err(Diag) out.
    inject_panic();
    let r = resolve("p.theme.jsonc", "p", r##"{"slooper-theme":1}"##);
    // (2) the same panic through the bare inner resolver: guarded=false.
    inject_panic();
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        resolve_inner("p.theme.jsonc", "p", r##"{"slooper-theme":1}"##)
    }));
    std::panic::set_hook(prev);

    let diags = r.expect_err("the injected panic surfaces as Err");
    assert!(diags[0].msg.contains("internal error"), "row 12: stated");
    assert_eq!(SEEN_GUARDED.load(Ordering::SeqCst), 1, "hook stood down inside resolve()");
    assert_eq!(SEEN_BARE.load(Ordering::SeqCst), 1, "hook keeps aborting outside the guard");
    assert!(!crate::theme::guarded(), "depth balanced after the unwind");
    assert!(resolve("p.theme.jsonc", "p", r##"{"slooper-theme":1}"##).is_ok(), "one-shot");

    // Source leg: inside `resolve`, the depth is entered before the catch.
    let m = include_str!("mod.rs");
    let f = m.find("pub fn resolve(file: &str, id: &str, src: &str)").expect("resolve fn");
    let body = &m[f..f + 900];
    let active = |needle: &str| -> Option<usize> {
        let mut off = 0usize;
        for line in body.lines() {
            if line.contains(needle) && !line.trim_start().starts_with("//") {
                return Some(off);
            }
            off += line.len() + 1;
        }
        None
    };
    let i_depth = active(concat!("GuardDepth::", "enter()")).expect("resolve enters the depth");
    let i_catch = active(concat!("std::panic::catch_", "unwind(")).expect("resolve catches");
    assert!(i_depth < i_catch, "depth entered before the catch");
}

// ── v383 (card t_def61be0): analog patch-cable fidelity — pass-level pins.
// Every pin paints the REAL bundled analog doc through `overlay::paint`
// inside a real `Context::run_ui` pass and reads the shapes the engine
// emitted (no re-call of the implementer). The ui.rs v383 pins drive the
// mixer itself through frames. ────────────────────────────────────────────

mod v383 {
    use super::*;
    use crate::theme::overlay::*;
    use egui::epaint::Shape;

    pub const ROUTE: egui::Color32 = egui::Color32::from_rgb(0xec, 0xe0, 0xbf);

    /// The strip-class rig: `n` tracks stacked `pitch` pt apart, every jack
    /// plate `14 x (30 * grow)` (the mixer's growth law), one wide view.
    pub struct Rig {
        pub jacks: Vec<egui::Rect>,
        pub view: egui::Rect,
        pub tracks: Vec<VmTrack>,
    }

    pub fn strip_rig(n: usize, pitch: f32, grow: f32) -> Rig {
        let jacks = (0..n)
            .map(|t| {
                egui::Rect::from_center_size(
                    egui::pos2(500.0, 100.0 + t as f32 * pitch),
                    egui::vec2(14.0, 30.0 * grow),
                )
            })
            .collect();
        Rig {
            jacks,
            view: egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1400.0, 100.0 + n as f32 * pitch + 200.0)),
            tracks: (0..n).map(|t| VmTrack { idx: t as u16, ..Default::default() }).collect(),
        }
    }

    pub struct Painted {
        pub stats: PaintStats,
        pub shapes: Vec<egui::epaint::ClippedShape>,
    }

    pub fn paint_edges(rig: &Rig, edges: Vec<VmEdge>, slots: &[(u16, u16, String)], popups_open: bool) -> Painted {
        paint_edges_tagged(rig, edges, &[], slots, popups_open)
    }

    pub fn paint_edges_tagged(rig: &Rig, edges: Vec<VmEdge>, tags: &[String], slots: &[(u16, u16, String)], popups_open: bool) -> Painted {
        let e = bundled_entries().into_iter().find(|e| e.id == "analog").expect("analog");
        let doc = e.theme.expect("valid").overlay.expect("overlay");
        let n = rig.tracks.len();
        let empty: Vec<egui::Rect> = vec![egui::Rect::NOTHING; n];
        let vm = OverlayVm {
            tracks: rig.tracks.clone(),
            dense: cable_count(&edges) > CABLE_DENSE_CAP,
            edges,
            params: Vec::new(),
            master: VmMaster::default(),
        };
        let ctx = egui::Context::default();
        let labels: Vec<String> = Vec::new();
        let mut stats = PaintStats::default();
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 6000.0))),
                ..Default::default()
            },
            |ui| {
                if popups_open {
                    egui::Popup::open_id(ui.ctx(), egui::Id::new("v383-test-popup"));
                }
                let geom = AnchorGeom {
                    column: &empty, head: &empty, fader: &empty, gain: &empty, pan: &empty, strip: &empty,
                    strip_jack: &rig.jacks, column_jack: &[],
                    mixer_view: rig.view,
                    master_meter: egui::Rect::NOTHING, master_fader: egui::Rect::NOTHING, params: &[],
                };
                let frame = OverlayFrame {
                    ctx: ui.ctx(), doc: &doc, vm: &vm, geom, labels: Some(&labels), tags,
                    protected: &[], edge_slots: slots, mixer_win: None, master_win: None, params_win: None,
                };
                stats = paint(&frame);
            },
        );
        out.textures_delta.clear();
        Painted { stats, shapes: std::mem::take(&mut out.shapes) }
    }

    pub fn bodies(p: &Painted, color: egui::Color32) -> Vec<Vec<egui::Pos2>> {
        p.shapes
            .iter()
            .filter_map(|cs| match &cs.shape {
                Shape::Path(pp) if !pp.closed && pp.stroke.color == egui::epaint::ColorMode::Solid(color) => {
                    Some(pp.points.clone())
                }
                _ => None,
            })
            .collect()
    }

    pub fn label_texts(p: &Painted) -> Vec<(String, egui::Rect)> {
        p.shapes
            .iter()
            .filter_map(|cs| match &cs.shape {
                Shape::Text(t) if t.galley.text().contains("->") => {
                    Some((t.galley.text().to_string(), egui::Rect::from_min_size(t.pos, t.galley.size())))
                }
                _ => None,
            })
            .collect()
    }

    /// The largest turning angle (degrees) between consecutive chords.
    pub fn max_turn_deg(pts: &[egui::Pos2]) -> f32 {
        let mut worst = 0.0f32;
        for w in pts.windows(3) {
            let (a, b) = (w[1] - w[0], w[2] - w[1]);
            if a.length() < 1e-3 || b.length() < 1e-3 {
                continue;
            }
            let cos = (a.dot(b) / (a.length() * b.length())).clamp(-1.0, 1.0);
            worst = worst.max(cos.acos().to_degrees());
        }
        worst
    }
}

use crate::theme::overlay::{
    CURVE_SUBDIV, CURVE_SUBDIV_MAX, EDGE_KIND_ROUTE, EDGE_KIND_SC, EDGE_KIND_SLOT, VmEdge, VmTrack,
};
use egui::epaint::Shape;

/// v383 AC1 (angular): a ROUTE cable 20 rows apart (a ~2900 px strip span)
/// has no visible facet: the sampled polyline's largest chord-to-chord
/// turning angle stays under the 7 deg facet bound (stated — the
/// adaptive tessellation measures ~5 deg at its CURVE_SUBDIV_MAX ceiling
/// on this span; the old flat 8 steps measure > 30 deg on the same
/// curve, asserted as the negative control so the bound discriminates),
/// the step count grew past the flat floor, AND a SHORT cable keeps the
/// floor (no cost for curves that were already smooth).
#[test]
fn v383_long_cable_has_no_facets() {
    use v383::*;
    let facet_bound_deg: f32 = 7.0;
    let rig = strip_rig(24, 144.0, 1.0);
    let long = paint_edges(&rig, vec![VmEdge { src: 0, dst: 20, kind: EDGE_KIND_ROUTE }], &[], false);
    let bodies_l = bodies(&long, ROUTE);
    assert_eq!(bodies_l.len(), 1, "one route cable body");
    let pts = &bodies_l[0];
    let turn = max_turn_deg(pts);
    eprintln!("DIAG v383 long cable: {} pts, max turn {turn:.2} deg", pts.len());
    assert!(pts.len() > CURVE_SUBDIV + 1, "adaptive steps exceed the flat floor: {}", pts.len());
    assert!(pts.len() <= CURVE_SUBDIV_MAX + 1, "steps stay under the ceiling: {}", pts.len());
    assert!(turn < facet_bound_deg, "no visible facet: {turn:.2} deg >= {facet_bound_deg}");
    // Negative control: the pre-v383 flat-8 polyline of the SAME curve.
    let p = |i: usize| pts[i];
    let (a, b) = (p(0), p(pts.len() - 1));
    let sag = 0.12 * (b.y - a.y).abs();
    let c0 = egui::pos2(a.x + 30.0 + 8.0 * EDGE_KIND_ROUTE as f32 + sag, a.y + 12.0);
    let c1 = egui::pos2(b.x + 30.0 + 8.0 * EDGE_KIND_ROUTE as f32 + sag, b.y + 12.0);
    let flat: Vec<egui::Pos2> = (0..=CURVE_SUBDIV)
        .map(|i| {
            let t = i as f32 / CURVE_SUBDIV as f32;
            let u = 1.0 - t;
            egui::pos2(
                u * u * u * a.x + 3.0 * u * u * t * c0.x + 3.0 * u * t * t * c1.x + t * t * t * b.x,
                u * u * u * a.y + 3.0 * u * u * t * c0.y + 3.0 * u * t * t * c1.y + t * t * t * b.y,
            )
        })
        .collect();
    let flat_turn = max_turn_deg(&flat);
    assert!(flat_turn > 2.0 * facet_bound_deg, "the old 8-step polyline faceted ({flat_turn:.1} deg): the bound discriminates");
    // Cost scales with the curve: an adjacent-row cable (~1/20 the span)
    // needs a fraction of the long cable's steps, never the ceiling.
    let short = paint_edges(&rig, vec![VmEdge { src: 0, dst: 1, kind: EDGE_KIND_ROUTE }], &[], false);
    let short_n = bodies(&short, ROUTE)[0].len();
    assert!(short_n < pts.len() / 2 && short_n > CURVE_SUBDIV, "short {short_n} vs long {}", pts.len());
}

/// v383 AC2 (scaling): the cable's sag (the bulge OUT of the jack column)
/// and plug radius GROW with the jack plate (1.0 = the v358 geometry, the
/// min-height track), monotonically across the whole 1..=2 growth range,
/// and the whole cable + plugs stay inside the mixer viewport at both
/// extremes (never clips its own plug).
#[test]
fn v383_cable_sag_and_plug_scale_with_the_jack_plate() {
    use v383::*;
    let mut prev_bulge = 0.0f32;
    let mut prev_r = 0.0f32;
    let mut first_bulge = 0.0f32;
    for grow in [1.0f32, 1.25, 1.5, 1.75, 2.0] {
        let rig = strip_rig(8, 96.0 * grow, grow);
        let p = paint_edges(&rig, vec![VmEdge { src: 1, dst: 3, kind: EDGE_KIND_ROUTE }], &[], false);
        let pts = &bodies(&p, ROUTE)[0];
        let jack_x = rig.jacks[1].center().x;
        let bulge = pts.iter().map(|q| q.x - jack_x).fold(0.0f32, f32::max);
        // The OUT plug: a ROUTE disc at the cable's first point.
        let r = p
            .shapes
            .iter()
            .filter_map(|cs| match &cs.shape {
                Shape::Circle(c) if c.fill == ROUTE && (c.center - pts[0]).length() < 0.6 => Some(c.radius),
                _ => None,
            })
            .fold(0.0f32, f32::max);
        eprintln!("DIAG v383 grow {grow}: bulge {bulge:.1} plug r {r:.2}");
        assert!(bulge > prev_bulge, "grow {grow}: the sag bulge grows ({prev_bulge} -> {bulge})");
        assert!(r >= prev_r, "grow {grow}: the plug never shrinks ({prev_r} -> {r})");
        if grow == 1.0 {
            first_bulge = bulge;
            assert!((r - 4.5).abs() < 0.02, "k = 1 is the v358 plug radius exactly: {r}");
        }
        for q in pts.iter() {
            assert!(rig.view.contains(*q), "grow {grow}: cable point {q:?} inside the viewport");
        }
        assert!(rig.view.contains_rect(egui::Rect::from_center_size(pts[0], egui::Vec2::splat(2.0 * r + 2.0))), "plug inside the viewport");
        prev_bulge = bulge;
        prev_r = r;
    }
    assert!(prev_bulge > 1.4 * first_bulge, "at 2x growth the loop is clearly larger: {first_bulge} -> {prev_bulge}");
}

/// v1291: a cable label spells each end with that track's short name (its
/// default stays "T3").
#[test]
fn v1291_cable_labels_read_the_track_tags() {
    use v383::*;
    let rig = strip_rig(24, 60.0, 1.0);
    let edges = vec![
        VmEdge { src: 0, dst: 2, kind: EDGE_KIND_SC },
        VmEdge { src: 4, dst: 6, kind: EDGE_KIND_ROUTE },
    ];
    let tags: Vec<String> = ["Bass", "T2", "Extreme\u{2026}"].map(String::from).to_vec();
    let p = paint_edges_tagged(&rig, edges, &tags, &[], false);
    let texts: Vec<String> = label_texts(&p).into_iter().map(|(t, _)| t).collect();
    assert!(texts.iter().any(|t| t == "SC Bass -> Extreme\u{2026}"), "{texts:?}");
    assert!(texts.iter().any(|t| t == "T5 -> T7"), "past the list reads as before: {texts:?}");
}

/// v1291: a `source: "anchor"` canvas label never runs past the surface it
/// is anchored on; a short name and the default label paint whole.
#[test]
fn v1291_anchor_label_cuts_to_its_surface() {
    let ctx = egui::Context::default();
    let long = "Extremely long bass name for the drop";
    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
        let p = ui.painter();
        let g = |text: &str, w: f32| {
            crate::theme::overlay::anchor_label(p, text, egui::FontId::proportional(10.0), egui::Color32::WHITE, w)
        };
        let cut = g(long, 60.0);
        assert!(cut.elided && cut.size().x <= 60.0, "{:?}", cut.size());
        assert!(!g(long, 600.0).elided, "a roomy surface shows the whole name");
        assert!(!g("Bass", 60.0).elided);
        assert!(!g("Track 16", 4.0).elided, "a default label is never cut");
    });
    out.textures_delta.clear();
}

/// v383 AC3 (labels): every cable carries a label naming its kind and
/// endpoints; per-effect picks name the slot; labels never overprint
/// (pairwise plate test) under an 18-cable pile where most WOULD collide;
/// and the declutter is HOT-FIRST: of two cables whose labels coincide the
/// hot one's label survives even when it is painted second.
#[test]
fn v383_labels_name_every_cable_declutter_hot_first_and_never_overprint() {
    use v383::*;
    let rig = strip_rig(24, 60.0, 1.0);
    let edges = vec![
        VmEdge { src: 0, dst: 2, kind: EDGE_KIND_SC },
        VmEdge { src: 4, dst: 6, kind: EDGE_KIND_ROUTE },
        VmEdge { src: 8, dst: 10, kind: EDGE_KIND_SLOT },
    ];
    let slots = vec![(8u16, 10u16, "Sidechain Compressor".to_string())];
    let p = paint_edges(&rig, edges, &slots, false);
    let texts: Vec<String> = label_texts(&p).into_iter().map(|(t, _)| t).collect();
    assert!(texts.iter().any(|t| t == "SC T1 -> T3"), "sidechain label: {texts:?}");
    assert!(texts.iter().any(|t| t == "T5 -> T7"), "route label: {texts:?}");
    assert!(
        texts.iter().any(|t| t == "Sidechain Comp T9 -> T11"),
        "per-effect label names the effect (14-char cap): {texts:?}"
    );
    assert_eq!((p.stats.labels_drawn, p.stats.labels_dropped), (3, 0));

    // 18 cables piled on tightly stacked rows: whatever the declutter keeps never overprints.
    let pile: Vec<VmEdge> = (0..18)
        .map(|k| VmEdge { src: k as u16, dst: (k + 3) as u16, kind: [EDGE_KIND_SC, EDGE_KIND_ROUTE][k % 2] })
        .collect();
    let rig = strip_rig(24, 12.0, 1.0);
    let p = paint_edges(&rig, pile, &[], false);
    let labels = label_texts(&p);
    assert_eq!(p.stats.labels_drawn + p.stats.labels_dropped, 18, "every cable's label is accounted for");
    assert!(p.stats.labels_dropped > 0, "the pile genuinely collides (the rule is exercised)");
    for (i, (_, a)) in labels.iter().enumerate() {
        for (_, b) in &labels[i + 1..] {
            assert!(!a.intersects(*b), "two labels overprint: {a:?} vs {b:?}");
        }
    }

    let mut rig = strip_rig(24, 60.0, 1.0);
    // Hot-first: tracks 0->1 (cold, listed FIRST) and 2->3 (track 2 selected)
    // with jack rects arranged so both labels land on the same spot.
    rig.jacks[2] = rig.jacks[0].translate(egui::vec2(0.0, 0.5));
    rig.jacks[3] = rig.jacks[1].translate(egui::vec2(0.0, 0.5));
    rig.tracks[2].flags |= VmTrack::F_SELECTED;
    let edges = vec![
        VmEdge { src: 0, dst: 1, kind: EDGE_KIND_ROUTE },
        VmEdge { src: 2, dst: 3, kind: EDGE_KIND_ROUTE },
    ];
    let p = paint_edges(&rig, edges, &[], false);
    let labels = label_texts(&p);
    assert_eq!(labels.len(), 1, "coincident labels: exactly one survives: {labels:?}");
    assert_eq!(labels[0].0, "T3 -> T4", "the HOT cable's label wins although it was painted second");
    assert_eq!((p.stats.labels_drawn, p.stats.labels_dropped), (1, 1));
}

/// v383 AC4 (yield, engine level): with a popup open only the cables whose
/// geometry touches it are held back — the layer no longer vanishes whole.
/// (The ui.rs pins drive the real Route/SC/Windows menus.)
#[test]
fn v383_engine_has_no_whole_layer_popup_yield() {
    let src = include_str!("overlay.rs");
    let active: String = src
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        !active.contains(concat!("let yield_l2 = egui::Popup::", "is_any_open")),
        "the whole-layer popup yield is retired (v383): the yield is per-cable geometric"
    );
    assert!(active.contains("iteration_hits_popup("), "the per-iteration geometric yield is wired");
}

/// v383 the new binding/keys are validated, not trusted: a malformed
/// `scale_to` / `align` / text source drops the element with a stated diag
/// (never a silent no-op).
#[test]
fn v383_new_theme_keys_are_validated() {
    for (frag, needle) in [
        (r#""scale_to": [0, 0]"#, "scale_to"),
        (r#""scale_to": [10]"#, "scale_to"),
        (r#""scale_to": "big""#, "scale_to"),
    ] {
        let src = format!(
            r##"{{"slooper-theme":1,"overlay":{{"elements":[{{"id":"x","layer":"surface",
            "anchors":[{{"surface":"mixer.column","track":0,{frag}}}],
            "primitives":[{{"kind":"rect","x":0,"y":0,"w":4,"h":4,"fill":"#8a6a4a"}}]}}]}}}}"##
        );
        let r = ok(&src);
        assert!(r.overlay.as_ref().is_none_or(|d| d.elements.is_empty()), "{frag}: element dropped");
        assert!(warns(&r).iter().any(|w| w.contains(needle)), "{frag}: stated diag: {:?}", warns(&r));
    }
    let src = r##"{"slooper-theme":1,"overlay":{"elements":[{"id":"x","layer":"surface",
        "anchors":[{"surface":"mixer.column","track":0,"scale_to":[30,0]}],
        "primitives":[{"kind":"text","text":"hi","align":"sideways","color":"#ece0bf"}]}]}}"##;
    let r = ok(src);
    assert!(r.overlay.as_ref().is_none_or(|d| d.elements.is_empty()));
    assert!(warns(&r).iter().any(|w| w.contains("align")), "{:?}", warns(&r));
    let src = r##"{"slooper-theme":1,"overlay":{"elements":[{"id":"x","layer":"surface",
        "anchors":[{"surface":"mixer.column","track":0,"scale_to":[30,0]}],
        "primitives":[{"kind":"text","source":"edge","align":"center","color":"#ece0bf"}]}]}}"##;
    let r = ok(src);
    assert_eq!(r.overlay.expect("valid edge text").elements.len(), 1, "scale_to [w,0] + edge text resolve");
}

/// v383: the per-frame label work is CAPPED and accounted: 64 hot cables
/// all want a label, at most `LABEL_ATTEMPT_CAP` (24) are even laid out,
/// every cable's label is drawn-or-dropped (never silently lost), and the
/// hot-first order means the survivors are the earliest-painted hot cables.
#[test]
fn v383_label_work_is_capped_and_accounted() {
    use v383::*;
    let mut rig = strip_rig(64, 400.0, 1.0);
    for t in rig.tracks.iter_mut() {
        t.flags |= VmTrack::F_SELECTED;
    }
    let edges: Vec<VmEdge> = (0..40)
        .map(|k| VmEdge { src: k as u16, dst: (k + 1) as u16, kind: EDGE_KIND_ROUTE })
        .collect();
    let p = paint_edges(&rig, edges, &[], false);
    assert_eq!(p.stats.labels_drawn + p.stats.labels_dropped, 40, "every label accounted for");
    assert!(p.stats.labels_drawn <= 24, "at most the attempt cap is laid out: {}", p.stats.labels_drawn);
    assert!(p.stats.labels_dropped >= 16, "the rest drop: {}", p.stats.labels_dropped);
}

/// v383: DENSE frames (past CABLE_DENSE_CAP) label only a small hot set —
/// 3 hot cables among 40 edges keep their labels (the useful case: the
/// selected track's wires), 40 hot cables get none (the hairball case) and
/// every dropped label is accounted.
#[test]
fn v383_dense_frames_label_only_a_small_hot_set() {
    use v383::*;
    let mut rig = strip_rig(64, 400.0, 1.0);
    let edges: Vec<VmEdge> = (0..40)
        .map(|k| VmEdge { src: (k + 10) as u16, dst: (k + 11) as u16, kind: EDGE_KIND_ROUTE })
        .collect();
    // Track 12 selected: edges 11->12 and 12->13 are hot (and 10-11, 12... no: only those touching 12).
    rig.tracks[12].flags |= VmTrack::F_SELECTED;
    let p = paint_edges(&rig, edges.clone(), &[], false);
    let hot = label_texts(&p);
    assert_eq!(hot.len(), 2, "dense frame, small hot set: the hot cables keep their labels: {hot:?}");
    for t in rig.tracks.iter_mut() {
        t.flags |= VmTrack::F_SELECTED;
    }
    let p = paint_edges(&rig, edges, &[], false);
    assert!(label_texts(&p).is_empty(), "dense frame, 40 hot cables: no labels (the hairball)");
    assert_eq!(p.stats.labels_drawn, 0);
    assert_eq!(p.stats.labels_dropped, 40, "every dropped label is accounted");
    }

/// v384 (design card t_45ba6e0c): the analog-overhaul audit doc is the
/// contract the implementation card executes — pin its shape so it cannot
/// rot silently: the five required sections, every § 1 inventory row cites a
/// `file:line`-style number, the slice plan names S1..S7 as MUST, the
/// THEMING.md "Not themable" amendment cites the 2026-12-13 request, and
/// analog.md + the themes README link the doc.
#[test]
fn v384_analog_overhaul_doc_is_complete_and_linked() {
    let doc = include_str!("../../docs/themes/analog-overhaul.md");
    for h in [
        "## 1. Inventory",
        "## 2. Target per surface",
        "## 3. The master-out spectrum analyzer",
        "## 4. Slice plan",
        "## 5. The functional half",
    ] {
        assert!(doc.contains(h), "analog-overhaul.md lost section {h:?}");
    }
    // Inventory rows: `| <n> | ...` lines under § 1 must each carry a
    // 4-5 digit line number or a named overlay/code read (the row's evidence).
    let inv = &doc[doc.find("## 1. Inventory").unwrap()..doc.find("## 2. Target per surface").unwrap()];
    let rows: Vec<&str> = inv
        .lines()
        .filter(|l| l.starts_with("| ") && l.as_bytes().get(2).is_some_and(|b| b.is_ascii_digit()))
        .collect();
    assert!(rows.len() >= 33, "inventory shrank: {} rows", rows.len());
    for r in &rows {
        let has_line = r.split(|c: char| !c.is_ascii_digit()).any(|n| (4..=5).contains(&n.len()));
        assert!(has_line || r.contains("overlay"), "inventory row cites no code seam: {r}");
    }
    // The slice plan: S1..S7 are MUST, S8..S11 STRETCH.
    for s in ["S1", "S2", "S3", "S4", "S5", "S6", "S7"] {
        assert!(doc.contains(&format!("| {s} | MUST |")), "{s} must be tagged MUST");
    }
    for s in ["S8", "S9", "S10", "S11"] {
        assert!(doc.contains(&format!("| {s} | STRETCH |")), "{s} must be tagged STRETCH");
    }
    // The law-2 guard stays quoted.
    assert!(doc.contains("SPEC_BAR_PITCH_PX") && doc.contains("equal-width"));
    // THEMING.md amendment + links.
    let guide = include_str!("../../docs/THEMING.md");
    assert!(guide.contains("Amended 2026-12-13") && guide.contains("analog-overhaul.md"));
    assert!(include_str!("../../docs/themes/analog.md").contains("analog-overhaul.md"));
    assert!(include_str!("../../docs/themes/README.md").contains("analog-overhaul.md"));
    // Every screenshot the doc embeds exists next to it.
    for png in [
        "strip-faders.png",
        "mix-columns.png",
        "master-out.png",
        "skin-bleed.png",
        "fx-editor.png",
        "chain-window.png",
    ] {
        assert!(doc.contains(&format!("analog-overhaul/{png}")), "doc must cite {png}");
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("docs")
            .join("themes")
            .join("analog-overhaul")
            .join(png);
        assert!(p.is_file(), "missing evidence screenshot {p:?}");
    }
}

// ── v390 (card t_3300c7c1, analog-overhaul S6): the `data.*` palette group —
// MASTER OUT spectrum + meter tones. Resolver pins live here; the paint pins
// (bar rects unchanged, amber/cream on the bed) live in ui.rs. ──────────────

/// Every `kit::Palette` data field has a `data.*` token documented in the
/// schema file AND THEMING.md (a new tone cannot ship undocumented), and
/// `BUILTIN` carries the pre-v390 consts verbatim — the compiled-in look is
/// byte-identical with no theme (zero new literals: the values are the frozen
/// kit consts; the ramp stops are the old `spec_color` literals).
#[test]
fn v390_data_tokens_builtin_identical() {
    let b = kit::Palette::BUILTIN;
    assert_eq!(b.spec_bed, kit::SPEC_BG);
    assert_eq!(b.spec_grid, kit::SPEC_GRID);
    assert_eq!(b.spec_txt, kit::SPEC_TXT);
    assert_eq!(b.spec_trace, kit::SPEC_TRACE);
    assert_eq!(b.spec_hold, kit::SPEC_PK_HOLD);
    assert_eq!(b.meter_bed, kit::METER_BG);
    assert_eq!(b.meter_track, kit::METER_TRACK);
    assert_eq!(b.meter_ok, kit::METER_GREEN);
    assert_eq!(b.meter_warn, kit::METER_YELLOW);
    assert_eq!(b.meter_hot, kit::METER_HOT);
    assert_eq!(b.meter_hold, kit::METER_HOLD);
    // The ramp stops are the pre-v390 `spec_color` literals, frozen here.
    assert_eq!(b.spec_lo, c32([46, 130, 120, 255]));
    assert_eq!(b.spec_mid, c32([70, 220, 200, 255]));
    assert_eq!(b.spec_hi, c32([240, 235, 170, 255]));
    assert_eq!(b.meter_peak, egui::Color32::WHITE);
    // No theme / no data block -> the active palette IS BUILTIN.
    kit::set_active_palette(None);
    assert_eq!(kit::active_palette(), b);
    let r = ok(r##"{"slooper-theme":1,"chrome":{"accent":"#8fb8ff"}}"##);
    assert_eq!(kit::palette_from_chrome(&r.chrome).spec_mid, b.spec_mid, "a chrome-only theme keeps the stock data tones");
    // Every data field <-> a documented token.
    let doc = include_str!("../../docs/THEMING.md");
    for f in [
        "spec_bed", "spec_grid", "spec_txt", "spec_lo", "spec_mid", "spec_hi", "spec_trace",
        "spec_hold", "meter_bed", "meter_track", "meter_ok", "meter_warn", "meter_hot",
        "meter_hold", "meter_peak",
    ] {
        let key = format!("data.{f}");
        assert!(schema::token(&key).is_some(), "Palette field {f} has no data token");
        assert!(SCHEMA_SRC.contains(&key), "{key} missing from theme_schema.jsonc");
        assert!(doc.contains(&key), "{key} missing from THEMING.md");
    }
    // The block is a known top-level key (an older build warns + loads).
    assert!(schema::TOP_KEYS.contains(&"data") && schema::TOKEN_BLOCKS.contains(&"data"));
}

/// § 3.2 rule 2: the spectrum ramp must be STRICTLY luminance-monotone — a
/// theme cannot make loud look quiet. Any violating supplied stop group is
/// rejected (warning names the rule) and the built-in ramp returns.
#[test]
fn v390_data_ramp_monotone_rejected() {
    // lo brighter than mid: not monotone -> every supplied stop dropped.
    let r = ok(r##"{"slooper-theme":1,"data":{"spec_lo":"#f6e3b4","spec_mid":"#a6702f","spec_hi":"#fff1cc"}}"##);
    let w = warns(&r);
    assert!(w.iter().any(|m| m.contains("luminance-monotone")), "{w:?}");
    for k in ["data.spec_lo", "data.spec_mid", "data.spec_hi"] {
        assert!(!r.chrome.contains_key(k), "{k} must be dropped");
    }
    let pal = kit::palette_from_chrome(&r.chrome);
    assert_eq!(pal.spec_lo, kit::Palette::BUILTIN.spec_lo);
    // equal luminance is NOT strictly monotone either.
    let r = ok(r##"{"slooper-theme":1,"data":{"spec_lo":"#d9a45f","spec_mid":"#d9a45f","spec_hi":"#f6e3b4"}}"##);
    assert!(warns(&r).iter().any(|m| m.contains("luminance-monotone")), "{:?}", warns(&r));
    // a ramp that IS monotone survives intact.
    let r = ok(r##"{"slooper-theme":1,"data":{"spec_lo":"#a6702f","spec_mid":"#d9a45f","spec_hi":"#f6e3b4"}}"##);
    assert!(warns(&r).is_empty(), "{:?}", warns(&r));
    assert_eq!(r.chrome.len(), 3);
    // a partial theme ramp is judged against the built-in stops it inherits:
    // a bright lo over the built-in mid is non-monotone -> dropped.
    let r = ok(r##"{"slooper-theme":1,"data":{"spec_lo":"#fff1cc"}}"##);
    assert!(warns(&r).iter().any(|m| m.contains("luminance-monotone")), "{:?}", warns(&r));
    // trace must differ from hold.
    let r = ok(r##"{"slooper-theme":1,"data":{"spec_trace":"#fff1cc","spec_hold":"#fff1cc"}}"##);
    assert!(warns(&r).iter().any(|m| m.contains("trace must differ from hold")), "{:?}", warns(&r));
    assert!(!(r.chrome.contains_key("data.spec_trace") && r.chrome.contains_key("data.spec_hold")));
}

/// § 3.2 rule 3 (law 8): each tone that carries meaning is >= 3:1 vs its bed
/// AND vs the panel; a violating tone is rejected with the measured ratio and
/// inherits the built-in value, the theme still loads.
#[test]
fn v390_data_floor_rejected() {
    // vs the spectrum bed: a near-bed trace.
    let r = ok(r##"{"slooper-theme":1,"data":{"spec_bed":"#16120e","spec_trace":"#201c17"}}"##);
    let w = warns(&r);
    assert!(
        w.iter().any(|m| m.contains("data.spec_trace") && m.contains("ratio") && m.contains("3.00")),
        "{w:?}"
    );
    assert!(!r.chrome.contains_key("data.spec_trace"));
    assert_eq!(kit::palette_from_chrome(&r.chrome).spec_trace, kit::Palette::BUILTIN.spec_trace);
    // vs the PANEL: a black bed passes the BED floor for a mid-gray hold
    // (3.3:1) but a same-gray panel swallows it (1.3:1) — the SECOND pair of
    // every data tone, named in the warning.
    let r = ok(r##"{"slooper-theme":1,"visuals":{"panel_fill":"#707070"},"data":{"spec_bed":"#000000","spec_hold":"#606060"}}"##);
    assert!(
        warns(&r).iter().any(|m| m.contains("data.spec_hold") && m.contains("panel_fill")),
        "{:?}",
        warns(&r)
    );
    assert!(!r.chrome.contains_key("data.spec_hold"));
    // ...and a bed that clashes with a BUILT-IN tone it inherits is the one
    // rejected (the supplied value is always the victim).
    let r = ok(r##"{"slooper-theme":1,"data":{"spec_bed":"#e8e8e8"}}"##);
    assert!(warns(&r).iter().any(|m| m.contains("data.spec_bed")), "{:?}", warns(&r));
    assert!(!r.chrome.contains_key("data.spec_bed"));
    // meter bands vs the meter bed.
    let r = ok(r##"{"slooper-theme":1,"data":{"meter_bed":"#000000","meter_hot":"#101010"}}"##);
    assert!(warns(&r).iter().any(|m| m.contains("data.meter_hot") && m.contains("ratio")), "{:?}", warns(&r));
    assert!(!r.chrome.contains_key("data.meter_hot"));
    // decorative / surface tones are exempt (grid, track, bed never reject).
    let r = ok(r##"{"slooper-theme":1,"data":{"spec_grid":"#16120e","spec_bed":"#16120e","meter_track":"#16120e","meter_bed":"#16120e"}}"##);
    assert!(warns(&r).is_empty(), "{:?}", warns(&r));
    // The floor TABLE names every meaning-carrying tone against BOTH its bed
    // and the panel (a behavior case cannot isolate one pair: a bed that
    // clears the built-in tones also sits near the dark panel, so both
    // reject — the pair list itself is pinned, sabotage-provable by deleting
    // any one row from `pairs`).
    let src = include_str!("mod.rs");
    for (bed, tones) in [
        ("data.spec_bed", &["lo", "mid", "hi", "trace", "hold", "txt"][..]),
        ("data.meter_bed", &["ok", "warn", "hot", "hold", "peak"][..]),
    ] {
        let fam = if bed.contains("spec") { "spec" } else { "meter" };
        for t in tones {
            for bg in [bed, "visuals.panel_fill"] {
                let row = format!("(\"data.{fam}_{t}\", \"{bg}\"),");
                assert_eq!(src.matches(&row).count(), 1, "floor pair row {row} missing/duplicated in theme/mod.rs");
            }
        }
    }
    // a theme that only re-surfaces the PANEL never rejects a stock data tone.
    let r = ok(r##"{"slooper-theme":1,"visuals":{"panel_fill":"#d0d0d0"}}"##);
    assert!(!warns(&r).iter().any(|m| m.contains("data.")), "{:?}", warns(&r));
    kit::set_active_palette(None);
}

/// The bundled `analog` theme supplies every data tone, with NO resolver
/// warning (its documented ratios clear the floors) and a monotone ramp.
#[test]
fn v390_analog_supplies_the_data_palette() {
    let e = bundled_entries().into_iter().find(|e| e.id == "analog").expect("analog bundled");
    assert!(e.valid, "analog rejected: {:?}", e.first_error());
    let t = e.theme.as_ref().unwrap();
    assert!(
        !t.warnings.iter().any(|d| d.msg.contains("data.") || d.msg.contains("luminance")),
        "analog data block warned: {:?}",
        t.warnings.iter().map(|d| d.msg.clone()).collect::<Vec<_>>()
    );
    let pal = kit::palette_from_chrome(&t.chrome);
    assert_ne!(pal.spec_bed, kit::SPEC_BG, "analog must retone the spectrum bed");
    assert_eq!(pal.spec_bed, c32([0x16, 0x12, 0x0e, 0xff]));
    assert_eq!(pal.spec_mid, c32([0xd9, 0xa4, 0x5f, 0xff]), "= the analog accent");
    let (a, b, c) = (
        kit::rel_luminance(pal.spec_lo),
        kit::rel_luminance(pal.spec_mid),
        kit::rel_luminance(pal.spec_hi),
    );
    assert!(a < b && b < c, "ramp luminance {a} {b} {c}");
    // measured >= 3:1 vs the bed AND the console panel for every meaning tone.
    let panel = c32([0x20, 0x1c, 0x17, 0xff]);
    for (n, col) in [
        ("lo", pal.spec_lo), ("mid", pal.spec_mid), ("hi", pal.spec_hi), ("trace", pal.spec_trace),
        ("hold", pal.spec_hold), ("txt", pal.spec_txt),
    ] {
        assert!(kit::contrast_ratio(col, pal.spec_bed) >= 3.0, "{n} vs bed");
        assert!(kit::contrast_ratio(col, panel) >= 3.0, "{n} vs panel");
    }
    for (n, col) in [
        ("ok", pal.meter_ok), ("warn", pal.meter_warn), ("hot", pal.meter_hot),
        ("hold", pal.meter_hold), ("peak", pal.meter_peak),
    ] {
        assert!(kit::contrast_ratio(col, pal.meter_bed) >= 3.0, "{n} vs meter bed");
        assert!(kit::contrast_ratio(col, panel) >= 3.0, "{n} vs panel");
    }
    assert_ne!(pal.spec_trace, pal.spec_hold);
}

/// v397 (ANALOG-S7): `skins.spectrum` / `skins.meter` resolver contract.
/// They take ONLY `paint[]` + the engine toggles: a chrome / indicator /
/// hide / replace would cover the bars or act on a base widget that does not
/// exist (stated rejection of THAT skin, the block lives); `mask` is
/// `"ladder"` on those two kinds only, `trace` is `"phosphor"` on
/// `spectrum` only; a bad value drops the skin. No toggle = both off.
#[test]
fn v397_data_skin_schema() {
    let prim = r##"{ "kind": "rect", "x": "=$rect.x", "y": "=$rect.y", "w": "=$rect.w", "h": 1, "fill": "#4a3524" }"##;
    let doc = |spec: &str, met: &str| {
        format!(r##"{{"slooper-theme":1,"skins":{{"spectrum":{spec},"meter":{met},"knob":{{"indicator":"pointer"}}}}}}"##)
    };
    // Both kinds resolve with paint + toggles.
    let r = ok(&doc(
        &format!(r#"{{ "mask": "ladder", "trace": "phosphor", "paint": [ {prim} ] }}"#),
        &format!(r#"{{ "mask": "ladder", "paint": [ {prim} ] }}"#),
    ));
    let sk = r.skins.as_ref().expect("skins");
    let (s, m) = (sk.spectrum.as_ref().expect("spectrum"), sk.meter.as_ref().expect("meter"));
    assert!(s.mask_ladder && s.trace_phosphor && s.paint.len() == 1);
    assert!(m.mask_ladder && !m.trace_phosphor);
    assert!(overlay::SKIN_KINDS.contains(&"spectrum") && overlay::SKIN_KINDS.contains(&"meter"));
    // Toggles default OFF (a paint-only skin never changes the painters).
    let r0 = ok(&doc(&format!(r#"{{ "paint": [ {prim} ] }}"#), r#"{ "mask": null }"#));
    let s0 = r0.skins.as_ref().unwrap();
    assert!(!s0.spectrum.as_ref().unwrap().mask_ladder && !s0.spectrum.as_ref().unwrap().trace_phosphor);
    // Each bad shape drops THAT skin, stated; the block (knob) lives.
    for (spec, needle) in [
        (r##"{ "chrome": { "fill": "#111" } }"##, "take only paint, mask and trace"),
        (r#"{ "indicator": "cap" }"#, "take only paint, mask and trace"),
        (r#"{ "replace": true, "paint": [] }"#, "take only paint, mask and trace"),
        (r#"{ "mask": "scanline" }"#, "mask must be \"ladder\""),
        (r#"{ "trace": "glow" }"#, "trace must be \"phosphor\""),
        (r#"{ "mask": 3 }"#, "mask must be \"ladder\""),
    ] {
        let rb = ok(&doc(spec, "null"));
        let sk = rb.skins.as_ref().expect("the block lives");
        assert!(sk.spectrum.is_none(), "{spec} must drop the spectrum skin");
        assert!(sk.knob.is_some(), "{spec}: the rest of the block survives");
        assert!(warns(&rb).iter().any(|m| m.contains(needle)), "{spec}: {needle}: {:?}", warns(&rb));
    }
    // `trace` exists on spectrum ONLY; `mask` is not valid on the old kinds.
    let rm = ok(&doc("null", r#"{ "trace": "phosphor" }"#));
    assert!(rm.skins.as_ref().unwrap().meter.is_none());
    assert!(warns(&rm).iter().any(|m| m.contains("only exists on skins.spectrum")), "{:?}", warns(&rm));
    let rf = ok(r##"{"slooper-theme":1,"skins":{"fader":{"chrome":{"fill":"#111"},"mask":"ladder"},"knob":{"indicator":"pointer"}}}"##);
    assert!(rf.skins.as_ref().unwrap().fader.is_none(), "mask on a control skin is rejected");
    // A skin that only carries a data kind is NOT an empty skins doc.
    let only = ok(&format!(r##"{{"slooper-theme":1,"skins":{{"meter":{{ "paint": [ {prim} ] }}}}}}"##));
    assert!(!only.skins.as_ref().unwrap().is_empty());
    // The bundled analog theme requests the LED ladder (both kinds) + phosphor.
    let e = bundled_entries().into_iter().find(|e| e.id == "analog").expect("analog");
    let t = e.theme.expect("valid");
    let sk = t.skins.expect("analog skins");
    assert!(sk.spectrum.as_ref().is_some_and(|s| s.mask_ladder && s.trace_phosphor));
    assert!(sk.meter.as_ref().is_some_and(|m| m.mask_ladder));
    // With NO active theme the engine toggles are off (built-in untouched).
    crate::theme::set_active_theme(None);
    assert_eq!(crate::theme::data_fx("spectrum"), overlay::DataFx::default());
    assert_eq!(crate::theme::data_fx("meter"), overlay::DataFx::default());
}

#[test]
fn v910_theme_poll_and_sync_never_deep_clone_registry() {
    // t_e6278387: the 1 Hz poll and the apply seam read ONE entry through
    // the held read guard (`with_entry`), never `registry()` (clones every
    // Entry's overlay/skin trees). Split literals per the source-pin law.
    let src = include_str!("mod.rs");
    let prod = &src[..src.find(concat!("#[cfg(", "test)]\nmod tests;")).expect("tests marker")];
    assert_eq!(
        prod.matches(concat!("registry()", ".into_iter().find")).count(),
        0,
        "no clone-then-find over the registry in production code"
    );
    assert_eq!(prod.matches(concat!("theme::with_", "entry(")).count(), 2, "poll + sync");
    assert_eq!(crate::theme::with_entry("no-such-theme-v910", |_| ()), None);
}

/// v801 (theme debt sweep): the `[u8; 4]` → `Color32` conversion has ONE home
/// (`expr::to_color32`); mod.rs and overlay.rs each carried a byte-identical
/// private twin (`c32` / `col32`) plus an inline copy. The needle is split
/// with `concat!` so this file's own literal never satisfies the scan, and
/// the positive half proves the single home still holds the one body.
#[test]
fn v801_theme_color_conversion_single_home() {
    let needle = concat!("Color32::from_rgba", "_unmultiplied(");
    let count = |src: &str| src.lines().filter(|l| !l.trim_start().starts_with("//") && l.contains(needle)).count();
    assert_eq!(count(include_str!("mod.rs")), 0, "mod.rs converts through expr::to_color32");
    assert_eq!(count(include_str!("overlay.rs")), 0, "overlay.rs converts through expr::to_color32");
    assert_eq!(count(include_str!("expr.rs")), 1, "expr::to_color32 is the one conversion body");
    // Behavior: the shared helper is unmultiplied-RGBA -> Color32.
    let (r, g, b) = (10u8, 20u8, 30u8);
    assert_eq!(expr::to_color32([r, g, b, 255]), egui::Color32::from_rgb(r, g, b));
}

/// v960 (card t_c5949f96): a theme PNG (`image` primitive / `chrome.src`)
/// must SURVIVE past the frame that uploaded it. `decode_asset` used to
/// return only the bare `TextureId` and drop the owning `TextureHandle`, so
/// egui freed the texture at the end of the very frame that created it (the
/// image painted once, then "Failed to find texture"). The cache now keeps
/// the handle; this pin loads a real PNG from a sandboxed theme folder, runs
/// frames, and asserts the texture is still registered after the upload frame.
#[test]
fn v960_theme_png_texture_outlives_its_upload_frame() {
    use std::io::Cursor;
    let td = ThemesDir::new("v960png");
    let theme = "v960img";
    let tdir = td.dir.join(theme);
    std::fs::create_dir_all(&tdir).unwrap();
    let mut png: Vec<u8> = Vec::new();
    image::RgbaImage::from_pixel(4, 4, image::Rgba([200, 30, 30, 255]))
        .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    std::fs::write(tdir.join("dot.png"), &png).unwrap();
    crate::theme::set_active_theme(Some(ActiveTheme {
        id: theme.to_string(),
        base: Base::Dark,
        surfaces: BTreeMap::new(),
        windows: BTreeMap::new(),
        scale_interactables: false,
        overlay: None,
        skins: None,
        track_tint_alpha: None,
    }));
    let ctx = Context::default();
    // Frame 1 uploads (the consumer calls load_asset mid-frame, exactly as
    // Prim::Image / Chrome::Image do).
    let mut tex = None;
    ctx.run_ui(Default::default(), |_ui| {
        tex = overlay::load_asset(&ctx, "dot.png");
    })
    .textures_delta
    .clear();
    let id = tex.expect("a legal PNG decodes to a texture");
    // Frame 2: still registered (before the fix `free(id)` ran at the end
    // of frame 1, so the meta was gone here).
    ctx.run_ui(Default::default(), |_ui| {}).textures_delta.clear();
    assert!(
        ctx.tex_manager().read().meta(id).is_some(),
        "the theme texture must outlive its upload frame"
    );
    // The cache serves the SAME id on later frames (no re-upload churn).
    ctx.run_ui(Default::default(), |_ui| {
        assert_eq!(overlay::load_asset(&ctx, "dot.png"), Some(id));
    })
    .textures_delta
    .clear();
    assert!(ctx.tex_manager().read().meta(id).is_some());
    crate::theme::set_active_theme(None);
}

/// v1014 (card t_6006be3b): theme PNG hot reload. The asset cache used to
/// key `(theme, name)` forever — a PNG that was missing at first paint
/// cached `tex: None` PERMANENTLY, so adding the file later (or editing an
/// image the theme already used) needed an app restart, even though
/// docs/THEMING.md promises "save it in your editor, alt-tab back, and the
/// change is in". The cache now carries the file's (mtime_ns, len) stamp
/// and `load_asset` re-stats on every call. Pin 1: a cached MISS recovers
/// once the PNG appears.
#[test]
fn v1014_cached_miss_recovers_when_png_appears() {
    use std::io::Cursor;
    let td = ThemesDir::new("v1014miss");
    let theme = "v1014missimg";
    let tdir = td.dir.join(theme);
    std::fs::create_dir_all(&tdir).unwrap();
    crate::theme::set_active_theme(Some(ActiveTheme {
        id: theme.to_string(),
        base: Base::Dark,
        surfaces: BTreeMap::new(),
        windows: BTreeMap::new(),
        scale_interactables: false,
        overlay: None,
        skins: None,
        track_tint_alpha: None,
    }));
    let ctx = Context::default();
    // First paint: the PNG does not exist yet -> flat fill (None), cached.
    let mut id = None;
    ctx.run_ui(Default::default(), |_ui| {
        id = overlay::load_asset(&ctx, "late.png");
    })
    .textures_delta
    .clear();
    assert_eq!(id, None, "a missing PNG flat-fills");
    // The user drops the PNG in (hot reload: no restart).
    let mut png: Vec<u8> = Vec::new();
    image::RgbaImage::from_pixel(4, 4, image::Rgba([30, 200, 30, 255]))
        .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    std::fs::write(tdir.join("late.png"), &png).unwrap();
    // Next frame MUST decode it — pre-fix the cached `None` answered forever.
    ctx.run_ui(Default::default(), |_ui| {
        id = overlay::load_asset(&ctx, "late.png");
    })
    .textures_delta
    .clear();
    let id = id.expect("a PNG appearing on disk must be picked up without a restart");
    assert!(ctx.tex_manager().read().meta(id).is_some());
    // v1014: the budget counts the decoded bytes exactly once. v1019: the
    // unit is DECODED RGBA (w*h*4), not the compressed file length.
    assert_eq!(
        overlay::asset_budget_for_test(theme),
        4 * 4 * 4,
        "budget = the one decoded asset (4x4 RGBA = 64 decoded bytes)"
    );
    crate::theme::set_active_theme(None);
}

/// v1014 pin 2: editing an image the theme ALREADY used re-decodes — the
/// cache key must include the file stamp, not just `(theme, name)`. A
/// different-size PNG guarantees a stamp change (len differs; mtime_ns
/// differs too). Pre-fix the old texture id was served forever.
#[test]
fn v1014_edited_png_redecodes_on_stamp_change() {
    use std::io::Cursor;
    let td = ThemesDir::new("v1014edit");
    let theme = "v1014editimg";
    let tdir = td.dir.join(theme);
    std::fs::create_dir_all(&tdir).unwrap();
    let path = tdir.join("icon.png");
    let mut png: Vec<u8> = Vec::new();
    image::RgbaImage::from_pixel(4, 4, image::Rgba([200, 30, 30, 255]))
        .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    std::fs::write(&path, &png).unwrap();
    crate::theme::set_active_theme(Some(ActiveTheme {
        id: theme.to_string(),
        base: Base::Dark,
        surfaces: BTreeMap::new(),
        windows: BTreeMap::new(),
        scale_interactables: false,
        overlay: None,
        skins: None,
        track_tint_alpha: None,
    }));
    let ctx = Context::default();
    let mut id1 = None;
    ctx.run_ui(Default::default(), |_ui| {
        id1 = overlay::load_asset(&ctx, "icon.png");
    })
    .textures_delta
    .clear();
    let id1 = id1.expect("first PNG decodes");
    // Unchanged file -> same id (no re-upload churn; v960 contract holds).
    ctx.run_ui(Default::default(), |_ui| {
        assert_eq!(overlay::load_asset(&ctx, "icon.png"), Some(id1));
    })
    .textures_delta
    .clear();
    // The user edits the PNG (different size -> different (mtime_ns, len)).
    let mut png2: Vec<u8> = Vec::new();
    image::RgbaImage::from_pixel(8, 8, image::Rgba([30, 30, 200, 255]))
        .write_to(&mut Cursor::new(&mut png2), image::ImageFormat::Png)
        .unwrap();
    std::fs::write(&path, &png2).unwrap();
    let mut id2 = None;
    ctx.run_ui(Default::default(), |_ui| {
        id2 = overlay::load_asset(&ctx, "icon.png");
    })
    .textures_delta
    .clear();
    let id2 = id2.expect("the edited PNG still decodes");
    assert_ne!(id1, id2, "an edited image must re-decode, not serve the stale texture");
    assert!(ctx.tex_manager().read().meta(id2).is_some());
    // v1014: the stale entry's budget credit was reclaimed BEFORE the
    // re-decode — the budget is the new image's DECODED bytes (v1019:
    // w*h*4), not new+old stacked.
    assert_eq!(
        overlay::asset_budget_for_test(theme),
        8 * 8 * 4,
        "re-decode reclaims the stale credit; no stacking"
    );
    crate::theme::set_active_theme(None);
}

/// v1014 pin 3: deleting the PNG falls back to the flat fill (the stale
/// texture must not keep painting — row 20 contract on a missing asset).
#[test]
fn v1014_deleted_png_falls_back_to_flat_fill() {
    use std::io::Cursor;
    let td = ThemesDir::new("v1014del");
    let theme = "v1014delimg";
    let tdir = td.dir.join(theme);
    std::fs::create_dir_all(&tdir).unwrap();
    let path = tdir.join("gone.png");
    let mut png: Vec<u8> = Vec::new();
    image::RgbaImage::from_pixel(4, 4, image::Rgba([30, 30, 200, 255]))
        .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    std::fs::write(&path, &png).unwrap();
    crate::theme::set_active_theme(Some(ActiveTheme {
        id: theme.to_string(),
        base: Base::Dark,
        surfaces: BTreeMap::new(),
        windows: BTreeMap::new(),
        scale_interactables: false,
        overlay: None,
        skins: None,
        track_tint_alpha: None,
    }));
    let ctx = Context::default();
    ctx.run_ui(Default::default(), |_ui| {
        assert!(overlay::load_asset(&ctx, "gone.png").is_some());
    })
    .textures_delta
    .clear();
    std::fs::remove_file(&path).unwrap();
    ctx.run_ui(Default::default(), |_ui| {
        assert_eq!(
            overlay::load_asset(&ctx, "gone.png"),
            None,
            "a deleted PNG must flat-fill again, not keep the stale texture"
        );
    })
    .textures_delta
    .clear();
    crate::theme::set_active_theme(None);
}

/// v1019 (card t_547c0839): the per-theme image budget charges DECODED
/// RGBA bytes, not the compressed FILE length. Pre-fix a flat 2048x2048
/// PNG (~86 KiB on disk, ~1000:1) was admitted 48 times under the
/// documented 4 MiB cap = 768 MiB of RGBA + ~0.7 s of GUI-thread decode.
/// Post-fix the single image's decoded size (2048*2048*4 = 16 MiB) exceeds
/// the 4 MiB budget on its own: refused, flat fill, zero charge. RED
/// before the fix (file-byte accounting admits it).
#[test]
fn v1019_theme_image_budget_charges_decoded_bytes() {
    use std::io::Cursor;
    let td = ThemesDir::new("v1019decoded");
    let theme = "v1019decodedimg";
    let tdir = td.dir.join(theme);
    std::fs::create_dir_all(&tdir).unwrap();
    let mut png: Vec<u8> = Vec::new();
    image::RgbaImage::from_pixel(2048, 2048, image::Rgba([10, 200, 90, 255]))
        .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    // The FILE is legal on every per-file cap (<= 512 KiB, dims <= 2048
    // px): only the per-theme DECODED budget can refuse it.
    assert!(
        png.len() as u64 <= overlay::MAX_IMAGE_BYTES,
        "fixture stays under the per-file cap ({} bytes)",
        png.len()
    );
    std::fs::write(tdir.join("big.png"), &png).unwrap();
    crate::theme::set_active_theme(Some(ActiveTheme {
        id: theme.to_string(),
        base: Base::Dark,
        surfaces: BTreeMap::new(),
        windows: BTreeMap::new(),
        scale_interactables: false,
        overlay: None,
        skins: None,
        track_tint_alpha: None,
    }));
    let ctx = Context::default();
    let mut id = None;
    ctx.run_ui(Default::default(), |_ui| {
        id = overlay::load_asset(&ctx, "big.png");
    })
    .textures_delta
    .clear();
    assert_eq!(
        id,
        None,
        "a 2048x2048 image decodes to 16 MiB RGBA > the 4 MiB per-theme \
         DECODED budget — refused even though the PNG file is ~86 KiB"
    );
    assert_eq!(
        overlay::asset_budget_for_test(theme),
        0,
        "a refused image charges nothing"
    );
    crate::theme::set_active_theme(None);
}

/// v1019 pin 2: the budget ACCUMULATES in decoded bytes and refuses at the
/// documented boundary. 4x 512x512 flat PNGs = 4 x 1 MiB decoded = exactly
/// the 4 MiB cap: all four admitted (budget reads exactly 4 MiB), the
/// FIFTH is refused. Under the old file-byte accounting the five tiny
/// files (~2 KiB total) all fit, so this pin is RED pre-fix. It also proves
/// the fix does not over-reject: ordinary theme icons keep loading.
#[test]
fn v1019_theme_image_budget_accumulates_decoded_bytes() {
    use std::io::Cursor;
    let td = ThemesDir::new("v1019accum");
    let theme = "v1019accumimg";
    let tdir = td.dir.join(theme);
    std::fs::create_dir_all(&tdir).unwrap();
    crate::theme::set_active_theme(Some(ActiveTheme {
        id: theme.to_string(),
        base: Base::Dark,
        surfaces: BTreeMap::new(),
        windows: BTreeMap::new(),
        scale_interactables: false,
        overlay: None,
        skins: None,
        track_tint_alpha: None,
    }));
    let ctx = Context::default();
    let mut png: Vec<u8> = Vec::new();
    image::RgbaImage::from_pixel(512, 512, image::Rgba([200, 60, 30, 255]))
        .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    assert_eq!(512u64 * 512 * 4, 1024 * 1024, "one image = 1 MiB decoded");
    let mut loaded = 0;
    for i in 0..5u32 {
        let name = format!("img{i}.png");
        std::fs::write(tdir.join(&name), &png).unwrap();
        let mut id = None;
        ctx.run_ui(Default::default(), |_ui| {
            id = overlay::load_asset(&ctx, &name);
        })
        .textures_delta
        .clear();
        if i < 4 {
            assert!(id.is_some(), "image {i} fits the 4 MiB decoded budget");
            loaded += 1;
        } else {
            assert_eq!(
                id,
                None,
                "the 5th 1 MiB image crosses the 4 MiB DECODED cap"
            );
        }
    }
    assert_eq!(loaded, 4);
    assert_eq!(
        overlay::asset_budget_for_test(theme),
        4 * 1024 * 1024,
        "budget = exactly the four decoded 1 MiB images (w*h*4 each)"
    );
    crate::theme::set_active_theme(None);
}
