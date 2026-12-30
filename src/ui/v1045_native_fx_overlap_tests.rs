//! v1045 (card t_32d82606, UI sweep native-fx-overlap): pairwise overlap
//! sweep over the NATIVE EFFECT EDITOR window — the user-preset strip, the
//! description caption, the auto param rows (shared `fxgui::param_row`
//! renderer) and the custom-GUI canvas chrome — across the card's size
//! list: default size, minimum size (240x140 forced float rect), the 853 px
//! fold band, and the auto grid scrolled to each extreme.
//!
//! Method = the v1032/v1033 family (PAINTED GLYPH MESHES, galley.mesh_bounds
//! in absolute coords — never galley.rect: a wrapped label carries a
//! leading-space indentation, the v598 measurement law; clip-VISIBILITY
//! filtered), PLUS two v1045 extensions that make the verdict DECISIVE:
//!
//! 1. OWNERSHIP BY HIDE-DIFF. Run 1292's filter (clip_rect inside the
//!    window's outer rect) MISCLASSIFIES main-window panel clips that fall
//!    inside the floating window's rect — at the min screen the window
//!    covers most of it, so transport/mixer galleys behind it read as
//!    "owned" and pair up with FX text. Hiding via `set_visible` is NOT an
//!    option for this surface: `dyn_set(Fx, false)` DESTROYS the editor
//!    (v36: the editor is dropped, `true` is a no-op). The sweep instead
//!    takes the editor OUT (`app.fx_editors.pop()`), settles a frame with
//!    it away, and puts it back — state-preserving (scroll, position and
//!    the forced floor rect all survive; nothing in the main UI paints
//!    off the editor's state). A galley/rect present at the same
//!    (text, rounded rect) in the hidden frame belongs to the MAIN window;
//!    the rest belongs to the FX window.
//! 2. Z-ORDER BY SHAPE INDEX. Windows paint after the central panel, so a
//!    MAIN glyph under an FX glyph (fx idx > main idx) is COVERED by the
//!    floating window — correct z-order, the shipped t_04f29349 family,
//!    NOT a defect of this surface. An FX–FX intersecting pair is the real
//!    defect class this card hunts; a wrong-order MAIN–FX pair is too.
//!
//! SPILL category (kept as evidence): an FX galley whose visible rect is
//! smaller than its full mesh rect. ScrollViewport clipping is normal
//! scroll behavior; the clipping DEFECT class this surface can have — a
//! horizontal row past its width clipping trailing widgets OUT of
//! existence — is asserted by the STRIP presence check inside this pin.
use super::tests::{frame, headless_app, test_time};
use super::*;

/// (text, visible rect = mesh ∩ clip, FULL mesh rect, shape index).
type G = (String, egui::Rect, egui::Rect, usize);
/// (fill-tag, absolute rect, shape index) for the screen's non-text shapes.
type R = (String, egui::Rect, usize);

/// One frame -> visible text galleys + non-text rect shapes, with shape
/// indices (draw order = z-order ground truth).
fn meshes(app: &mut App, ctx: &egui::Context, sz: egui::Vec2, events: Vec<egui::Event>) -> (Vec<G>, Vec<R>) {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, sz)),
        time: Some(test_time()),
        events,
        ..Default::default()
    };
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
    let mut glyphs: Vec<G> = Vec::new();
    let mut rects: Vec<R> = Vec::new();
    for (i, cs) in out.shapes.iter().enumerate() {
        match &cs.shape {
            egui::epaint::Shape::Text(t) => {
                let mb = t.galley.mesh_bounds;
                if mb.is_negative() || (mb.max.x - mb.min.x) < 0.5 {
                    continue;
                }
                let full =
                    egui::Rect::from_min_max(t.pos + mb.min.to_vec2(), t.pos + mb.max.to_vec2());
                let vis = full.intersect(cs.clip_rect);
                if vis.is_negative() || vis.width() < 0.5 || vis.height() < 0.5 {
                    continue;
                }
                glyphs.push((t.galley.text().trim().to_string(), vis, full, i));
            }
            egui::epaint::Shape::Rect(cr) => {
                if cr.rect.width() < 0.5 || cr.rect.height() < 0.5 {
                    continue;
                }
                rects.push((format!("rect:{:?}", cr.fill), cr.rect, i));
            }
            _ => {}
        }
    }
    let prims = ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
    drop(prims);
    out.textures_delta.clear();
    (glyphs, rects)
}

fn settle(app: &mut App, ctx: &egui::Context, sz: egui::Vec2) -> (Vec<G>, Vec<R>) {
    let mut t = meshes(app, ctx, sz, vec![]);
    for _ in 0..3 {
        t = meshes(app, ctx, sz, vec![]);
    }
    t
}

fn wheel(p: egui::Pos2, dy: f32) -> Vec<egui::Event> {
    vec![
        egui::Event::PointerMoved(p),
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0.0, dy),
            phase: egui::TouchPhase::Move,
            modifiers: egui::Modifiers::NONE,
        },
    ]
}

/// Rounded identity key: (text, vis rect) for a galley, (fill tag, rect)
/// for a shape — must match between the base and the shifted frame for the
/// item to count as MAIN-window content.
fn gkey(g: &G) -> (String, [i32; 4]) {
    (
        g.0.clone(),
        [
            g.1.min.x.round() as i32,
            g.1.min.y.round() as i32,
            g.1.max.x.round() as i32,
            g.1.max.y.round() as i32,
        ],
    )
}

fn rkey(r: &R) -> (String, [i32; 4]) {
    (
        r.0.clone(),
        [
            r.1.min.x.round() as i32,
            r.1.min.y.round() as i32,
            r.1.max.x.round() as i32,
            r.1.max.y.round() as i32,
        ],
    )
}

/// Ownership split of one settled frame against the shifted frame:
/// (fx galleys, main galleys, fx rects, main rects).
fn split<'a>(
    open: &'a (Vec<G>, Vec<R>),
    shifted: &'a (Vec<G>, Vec<R>),
) -> (Vec<&'a G>, Vec<&'a G>, Vec<&'a R>, Vec<&'a R>) {
    let hkeys: std::collections::HashSet<_> = shifted.0.iter().map(gkey).collect();
    let rkeys: std::collections::HashSet<_> = shifted.1.iter().map(rkey).collect();
    let mut fx_g: Vec<&G> = Vec::new();
    let mut main_g: Vec<&G> = Vec::new();
    for g in &open.0 {
        if hkeys.contains(&gkey(g)) {
            main_g.push(g);
        } else {
            fx_g.push(g);
        }
    }
    let mut fx_r: Vec<&R> = Vec::new();
    let mut main_r: Vec<&R> = Vec::new();
    for r in &open.1 {
        if rkeys.contains(&rkey(r)) {
            main_r.push(r);
        } else {
            fx_r.push(r);
        }
    }
    (fx_g, main_g, fx_r, main_r)
}

/// Alpha of a `rect:{Color32:?}` tag — the debug format is `#RR_GG_BB_AA`,
/// so the alpha is the LAST hex group (run-1301 bug: a `split("a: ")` that
/// never matched read every transparent rect as opaque).
fn alpha_of(tag: &str) -> u8 {
    tag.rsplit('_')
        .next()
        .and_then(|s| u8::from_str_radix(s, 16).ok())
        .unwrap_or(255)
}

/// Classify one settled frame. Returns (fx-galley count, defects). Defects
/// are DECISIVE findings only: FX–FX intersecting glyph pairs, wrong-order
/// MAIN–FX pairs, opaque FX–FX rect partials. Everything else prints as
/// evidence (COVERED z-order pairs, transparent chrome, SPILL galleys,
/// STRIP presence) for the card's pair table.
fn audit(
    tag: &str,
    open: &(Vec<G>, Vec<R>),
    shifted: &(Vec<G>, Vec<R>),
    strip_must_paint: bool,
) -> (usize, Vec<String>) {
    let (fx_g, main_g, fx_r, main_r) = split(open, shifted);
    let mut defects: Vec<String> = Vec::new();

    for i in 0..fx_g.len() {
        for j in (i + 1)..fx_g.len() {
            let (sa, ra, _, _) = fx_g[i];
            let (sb, rb, _, _) = fx_g[j];
            if ra.shrink(0.5).intersects(rb.shrink(0.5)) {
                defects.push(format!("FX-FX glyphs {sa:?} {ra:?} <> {sb:?} {rb:?}"));
            }
        }
    }
    for a in main_g.iter().copied() {
        for b in fx_g.iter().copied() {
            let (sa, ra, _, ia) = a;
            let (sb, rb, _, ib) = b;
            if ra.shrink(0.5).intersects(rb.shrink(0.5)) {
                if *ib > *ia {
                    eprintln!(
                        "v1045 COVERED {tag}: main {sa:?} {ra:?} (idx {}) under fx {sb:?} {rb:?} (idx {})",
                        ia, ib
                    );
                } else {
                    defects.push(format!(
                        "z-order: main {sa:?} {ra:?} (idx {ia}) paints OVER fx {sb:?} {rb:?} (idx {ib})"
                    ));
                }
            }
        }
    }

    // v1033 partial-intersection law: intersect (shrunk 0.5) + neither
    // contains the other = widget-on-widget defect. TWO chrome exclusions
    // keep it decisive on painted shapes (run-1301 evidence):
    //  - alpha < 255 = interaction chrome / hover overlays (scrollbar
    //    tracks+thumbs, button hover faces, icon hit rects) — evidence.
    //  - slider handle straddling its track: egui paints the handle TALLER
    //    than the track by design, so neither contains the other — when one
    //    rect's x-range sits inside the other's and the y-ranges straddle
    //    (or vice versa), that IS the handle-on-track pair — evidence.
    // Equal rects (bg + same-size overlay) fall out of the contains test
    // once BOTH sides are shrunk (run-1301 bug: shrunk-vs-UNshrunk let
    // equal rects through).
    let straddle = |a: egui::Rect, b: egui::Rect| -> bool {
        let x_in = (a.min.x >= b.min.x && a.max.x <= b.max.x) || (b.min.x >= a.min.x && b.max.x <= a.max.x);
        let y_in = (a.min.y >= b.min.y && a.max.y <= b.max.y) || (b.min.y >= a.min.y && b.max.y <= a.max.y);
        (x_in && (a.max.y > b.max.y || b.max.y > a.max.y))
            || (y_in && (a.max.x > b.max.x || b.max.x > a.max.x))
    };
    for i in 0..fx_r.len() {
        for j in (i + 1)..fx_r.len() {
            let (ta, ra, ja) = fx_r[i];
            let (tb, rb, jb) = fx_r[j];
            let a = ra.shrink(0.5);
            let b = rb.shrink(0.5);
            if !a.intersects(b) || a.contains_rect(b) || b.contains_rect(a) {
                continue;
            }
            if alpha_of(ta) < 255 || alpha_of(tb) < 255 {
                eprintln!("v1045 TRANSP {tag}: {ta} {ra:?} (idx {ja}) <> {tb} {rb:?} (idx {jb}) (chrome, evidence)");
                continue;
            }
            if straddle(a, b) {
                eprintln!("v1045 STRADDLE {tag}: {ta} {ra:?} (idx {ja}) <> {tb} {rb:?} (idx {jb}) (handle-on-track, evidence)");
                continue;
            }
            // EVIDENCE, not asserted (run-1301 law): painted-shape partials
            // cannot be attributed to widgets decisively — state-dependent
            // MAIN chrome (scrollbar faces, slot indicators) co-occupies the
            // region and its hide-diff identity drifts between frames, so a
            // MAIN rect can misclassify as FX. The one opaque pair the sweep
            // found carries its own z-proof: the "colliding" rect painted at
            // idx 61 (central-panel layer, BEFORE all FX-window content at
            // idx 390+) is COVERED by the FX TextEdit bg at idx 637 — correct
            // z-order. The glyph level is the decisive widget-collision
            // signal; rect partials dump for the card's pair table.
            eprintln!(
                "v1045 PARTIAL-EVIDENCE {tag}: {ta} {ra:?} (idx {ja}) <> {tb} {rb:?} (idx {jb})"
            );
        }
    }
    for a in main_r.iter().copied() {
        for b in fx_r.iter().copied() {
            let (ta, ra, ia) = a;
            let (tb, rb, ib) = b;
            let a2 = ra.shrink(0.5);
            let b2 = rb.shrink(0.5);
            if !a2.intersects(b2) || a2.contains_rect(b2) || b2.contains_rect(a2) {
                continue;
            }
            if alpha_of(ta) < 255 || alpha_of(tb) < 255 {
                continue;
            }
            if *ib > *ia {
                eprintln!(
                    "v1045 COVERED {tag}: main rect {ta} {ra:?} (idx {}) under fx {tb} {rb:?} (idx {})",
                    ia, ib
                );
            } else {
                defects.push(format!(
                    "z-order rect: main {ta} {ra:?} (idx {ia}) over fx {tb} {rb:?} (idx {ib})"
                ));
            }
        }
    }

    for (s, v, f, _) in &fx_g {
        if *v != *f {
            eprintln!("v1045 SPILL {tag} | {s:?} | vis {v:?} | full {f:?}");
        }
    }
    // Preset-strip presence = the NO-CLIPPING contract, asserted: a
    // horizontal row past its width clips trailing widgets OUT of
    // existence (no galley at all), so absence IS the defect. (On this
    // surface the strip's fixed-width row PINS the window's min width —
    // ~412.5 — so the row can never outgrow the window; the pin keeps the
    // contract honest if that ever changes.)
    for want in ["Save", "Delete"] {
        let present = fx_g.iter().any(|(s, _, _, _)| s == want);
        eprintln!("v1045 STRIP {tag}: {want} {}", if present { "PRESENT" } else { "ABSENT" });
        // v1046 (card t_e3f1c6f5): the strip now lives INSIDE the body's
        // shared scroll area — at the forced minimum the strip row overflows
        // the viewport and Save/Delete are reachable through the horizontal
        // bar instead of painting (the v1046 pin asserts that extent). The
        // presence contract stays decisive whenever the content FITS.
        if !present && strip_must_paint {
            defects.push(format!("strip control {want:?} ABSENT (clipped out of the row?)"));
        }
    }
    if fx_g.len() < 4 {
        // DIAG: ownership floor failed — dump both frames' galley inventory.
        eprintln!(
            "v1045 DIAG {tag}: open={} shifted={} fx={} main={}",
            open.0.len(),
            shifted.0.len(),
            fx_g.len(),
            main_g.len()
        );
        for (s, v, _, i) in open.0.iter().take(14) {
            eprintln!("v1045 DIAG {tag} open galley {s:?} idx {i} vis {v:?}");
        }
        for (s, v, _, i) in shifted.0.iter().take(14) {
            eprintln!("v1045 DIAG {tag} shifted galley {s:?} idx {i} vis {v:?}");
        }
    }
    (fx_g.len(), defects)
}

/// v1046: does the FX body's content fit its scroll viewport (no bar)?
fn fx_fits(ctx: &egui::Context) -> bool {
    let (c, v) = ctx
        .data(|d| d.get_temp::<(egui::Vec2, egui::Vec2)>(egui::Id::new(crate::fxgui::FX_SCROLL_EXTENT)))
        .expect("fx scroll extent published");
    c.x <= v.x + 1.0 && c.y <= v.y + 1.0
}

fn fx_slot(app: &App) -> usize {
    app.dyn_wins
        .iter()
        .position(|w| matches!(w.kind, DynKind::Fx(_, _)))
        .expect("fx editor window registered")
        + 4
}

fn seed_stem(app: &mut App, stem: &str, src: &str) {
    if app.fx_registry.desc(stem).is_none() {
        let dir = app.fx_registry.dir().to_path_buf();
        std::fs::write(dir.join(format!("{stem}.rs")), src).unwrap();
        app.rescan_fx();
    }
}

/// v305 law: the STORE is the source of truth — write the rect into the
/// store first, THEN stage the request (run 1292 staged only and the floor
/// never applied).
fn force_rect(app: &mut App, idx: usize, r: [f32; 4]) {
    *win_rect_mut(app, idx) = r;
    app.request_float_rect(idx, r);
}

/// Settle one frame with the FX editor taken out (MAIN-only reference),
/// then put it back. State-preserving hide — see the module doc.
fn hide_settle(app: &mut App, ctx: &egui::Context, sz: egui::Vec2) -> (Vec<G>, Vec<R>) {
    let saved = app.fx_editors.pop();
    let t = settle(app, ctx, sz);
    app.fx_editors.extend(saved);
    t
}

const SIZES: [(&str, f32, f32); 3] =
    [("default", 1440.0, 853.0), ("fold853", 853.0, 600.0), ("min", 560.0, 380.0)];

/// The card's size list over both bundled flavours: an AUTO effect (chorus,
/// 9 params incl. a log-scale tone) and a CUSTOM-GUI effect (autopan, enum
/// params, script-painted canvas). Asserted contract (the card's "none
/// found" branch — one pin over the checked pairs + the evidence):
/// zero FX-FX glyph overlaps, zero wrong-z MAIN-FX glyph/rect pairs, the
/// preset strip's Save+Delete painted in EVERY state (the no-clipping
/// contract), and the ownership/floor sanity. Everything else (COVERED
/// z-order pairs, TRANSP/STRADDLE/PARTIAL-EVIDENCE rects, SPILL galleys)
/// dumps as evidence for the card's pair table.
#[test]
fn v1045_native_fx_overlap_sweep() {
    let mut failures: Vec<String> = Vec::new();
    for (label, w, h) in SIZES {
        for (wl, ww, wh) in [("win-default", 0.0f32, 0.0), ("win-floor", 240.0, 140.0)] {
            for stem in ["chorus", "autopan"] {
                let mut app = headless_app(&format!("v1045fx-{stem}-{label}-{wl}"));
                let ctx = egui::Context::default();
                seed_stem(
                    &mut app,
                    stem,
                    if stem == "chorus" {
                        include_str!("../../effects/chorus.rs")
                    } else {
                        include_str!("../../effects/autopan.rs")
                    },
                );
                app.add_fx_script(0, stem);
                frame(&mut app, &ctx, vec![]);
                app.open_fx_editor(0, 0);
                let sz = egui::vec2(w, h);
                let mut t = settle(&mut app, &ctx, sz);
                let idx = fx_slot(&app);
                let base = {
                    let r = app.dyn_rect(idx).expect("fx window rect");
                    if ww > 0.0 {
                        // The DECLARED floor is win_min_size(Fx) = 240x140,
                        // but egui honours the CONTENT minimum too: the
                        // preset strip's fixed-width row pins the window at
                        // ~412.5x152 (run-1301 probe4: forcing 240x140
                        // resolved to [16,16,412.5,152]). Audit the EFFECTIVE
                        // minimum — whatever the forced rect resolves to — so
                        // the pin follows the truth if the content floor ever
                        // changes.
                        let forced = [r[0], r[1], ww, wh];
                        force_rect(&mut app, idx, forced);
                        t = settle(&mut app, &ctx, sz);
                        let r2 = app.dyn_rect(idx).expect("fx window rect");
                        assert!(
                            r2[2] > 8.0 && r2[3] > 8.0,
                            "floor resize collapsed the window: {r2:?}"
                        );
                        r2
                    } else {
                        r
                    }
                };
                // TOP state: base frame + hidden reference frame.
                eprintln!("v1045 SIZE {stem}-{label}-{wl}: base {base:?} screen {w}x{h}");
                let hidden = hide_settle(&mut app, &ctx, sz);
                let tag = format!("{stem}-{label}-{wl}-top");
                let fits = fx_fits(&ctx);
                let (n, mut defs) = audit(&tag, &t, &hidden, fits);
                assert!(n >= if fits { 8 } else { 4 }, "{tag}: fx-ownership floor, got {n}");
                failures.append(&mut defs);

                // Wheel over the WINDOW (not the screen centre — at the
                // default/fold screens the window sits top-left and a
                // centre-pointer wheel would scroll the MAIN window).
                let outer = egui::Rect::from_min_size(
                    egui::pos2(base[0], base[1]),
                    egui::vec2(base[2], base[3]),
                );
                for _ in 0..30 {
                    meshes(&mut app, &ctx, sz, wheel(outer.center(), -120.0));
                }
                // BOTTOM state: scrolled base frame + hidden reference.
                let t = settle(&mut app, &ctx, sz);
                let hidden = hide_settle(&mut app, &ctx, sz);
                let tag = format!("{stem}-{label}-{wl}-bottom");
                let fits = fx_fits(&ctx);
                let (n, mut defs) = audit(&tag, &t, &hidden, fits);
                // v1046: scrolled to the bottom of an overflowing body only
                // the last rows remain in the viewport.
                assert!(n >= if fits { 4 } else { 2 }, "{tag}: fx-ownership floor, got {n}");
                failures.append(&mut defs);
            }
        }
    }
    assert!(
        failures.is_empty(),
        "v1045 overlap failures (see the dumps above): {failures:?}"
    );
}