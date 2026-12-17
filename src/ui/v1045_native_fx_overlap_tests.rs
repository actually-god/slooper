//! v1045 (card t_32d82606, UI sweep native-fx-overlap): pairwise overlap
//! sweep over the NATIVE EFFECT EDITOR window — the user-preset strip, the
//! description caption, the auto param rows (shared `fxgui::param_row`
//! renderer) and the custom-GUI canvas chrome — across the card's size
//! list: default size, minimum size (the 240x140 float floor), the 853 px
//! fold band, and the auto grid scrolled to each extreme.
//!
//! Method = the v1032/v1033 family: PAINTED GLYPH MESHES (galley.mesh_bounds
//! in absolute coords — never galley.rect: a wrapped label carries a
//! leading-space indentation, the v598 measurement law), clip-VISIBILITY
//! filtered (a row half-scrolled under a fold paints but is clipped away),
//! ownership = clip_rect inside the window's outer rect (cross-window
//! show-through is the shipped t_04f29349 family, NOT this card).
//! SPILL category: a shape whose painted rect touches the window but whose
//! clip rect leaves it — a control clipped at the window edge still paints
//! its galley, so a raw-rect presence check cannot see the clipping.
//! v1033 extension for the "widgets, labels, handles or painted assets"
//! wording: the sweep ALSO collects the window's own non-text Rect shapes
//! (widget backgrounds, separators, canvas) and flags PARTIAL intersections
//! — two widget rects overlapping without either CONTAINING the other = a
//! widget-on-widget defect; containment (window chrome over a widget, a
//! widget's bg over its fill) is correct z-order and stays. Fully
//! transparent rects (alpha 0) are interaction chrome (scrollbar strips),
//! excluded from the assert, printed as evidence.
use super::tests::{frame, headless_app, test_time};
use super::*;

/// (text, visible rect = mesh ∩ clip, clip rect, FULL mesh rect).
type G = (String, egui::Rect, egui::Rect, egui::Rect);
/// (fill-tag, absolute rect, clip) for the window's own non-text shapes.
type R = (String, egui::Rect, egui::Rect);

/// One frame -> visible text galleys + non-text rect shapes of the screen.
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
    for cs in &out.shapes {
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
                glyphs.push((t.galley.text().trim().to_string(), vis, cs.clip_rect, full));
            }
            egui::epaint::Shape::Rect(cr) => {
                if cr.rect.width() < 0.5 || cr.rect.height() < 0.5 {
                    continue;
                }
                rects.push((format!("rect:{:?}", cr.fill), cr.rect, cs.clip_rect));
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

/// Owned galleys + rects of one surface; overlap evidence dump. Returns
/// (owned glyph count, glyph overlap pairs, rect partial pairs).
fn report(tag: &str, t: &(Vec<G>, Vec<R>), outer: egui::Rect) -> (usize, usize, usize) {
    let (glyphs, rects) = t;
    let owned: Vec<&G> = glyphs
        .iter()
        .filter(|(_, _, c, _)| outer.expand(1.0).contains_rect(*c))
        .collect();
    let spill: Vec<&G> = glyphs
        .iter()
        .filter(|(s, v, c, f)| {
            !outer.expand(1.0).contains_rect(*c)
                && !f.intersect(outer.expand(4.0)).is_negative()
                && !v.is_negative()
        })
        .collect();
    let owned_r: Vec<&R> = rects
        .iter()
        .filter(|(_, _, c)| outer.expand(1.0).contains_rect(*c))
        .collect();
    let mut pairs = 0;
    for i in 0..owned.len() {
        for j in (i + 1)..owned.len() {
            let (sa, ra, _, _) = owned[i];
            let (sb, rb, _, _) = owned[j];
            if ra.shrink(0.5).intersects(rb.shrink(0.5)) {
                pairs += 1;
                eprintln!("v1045 OVERLAP {tag}: {sa:?} {ra:?} <> {sb:?} {rb:?}");
            }
        }
    }
    // v1033 partial-intersection law: both rects intersect (shrunk 0.5) and
    // NEITHER contains the other = widget-on-widget defect. Transparent
    // rects (alpha 0) are interaction chrome (scrollbar strips) -> evidence
    // only, never asserted.
    let alpha_of = |tag: &str| -> u8 {
        tag.split("a: ")
            .nth(1)
            .and_then(|s| s.split(|c| c == '}' || c == ' ' || c == ',').next())
            .and_then(|s| s.parse().ok())
            .unwrap_or(255)
    };
    let mut partial = 0;
    for i in 0..owned_r.len() {
        for j in (i + 1)..owned_r.len() {
            let (ta, ra, _) = owned_r[i];
            let (tb, rb, _) = owned_r[j];
            let a = ra.shrink(0.5);
            let b = rb.shrink(0.5);
            if !a.intersects(b) || a.contains_rect(*rb) || b.contains_rect(*ra) {
                continue;
            }
            if alpha_of(ta) == 0 || alpha_of(tb) == 0 {
                eprintln!("v1045 TRANSP {tag}: {ta} {ra:?} <> {tb} {rb:?} (interaction chrome, evidence only)");
                continue;
            }
            partial += 1;
            eprintln!("v1045 PARTIAL {tag}: {ta} {ra:?} <> {tb} {rb:?}");
        }
    }
    for (s, v, _, f) in &owned {
        eprintln!("v1045 GALLEY {tag} | owned | {s:?} | vis {v:?} | full {f:?}");
    }
    for (s, v, c, f) in &spill {
        eprintln!("v1045 GALLEY {tag} | SPILL | {s:?} | vis {v:?} | clip {c:?} | full {f:?}");
    }
    eprintln!(
        "v1045 {tag}: {} owned, {} spill, {pairs} glyph pairs, {partial} rect-partials, outer {outer:?}",
        owned.len(),
        spill.len()
    );
    (owned.len(), pairs, partial)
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

const SIZES: [(&str, f32, f32); 3] =
    [("default", 1440.0, 853.0), ("fold853", 853.0, 600.0), ("min", 560.0, 380.0)];

/// The card's size list over both bundled flavours: an AUTO effect (chorus,
/// 9 params incl. a log-scale tone) and a CUSTOM-GUI effect (autopan, enum
/// params, script-painted canvas). Probe build: dumps every owned/spill
/// galley, every overlap and every rect partial, and COLLECTS all failures
/// so one run yields the full evidence (assert only at the end).
#[test]
fn v1045_probe_native_fx_overlap_sweep() {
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
                let t = settle(&mut app, &ctx, sz);
                let idx = fx_slot(&app);
                let t = if ww > 0.0 {
                    let r = app.dyn_wins[idx - 4].rect;
                    app.request_float_rect(idx, [r[0], r[1], ww, wh]);
                    settle(&mut app, &ctx, sz)
                } else {
                    t
                };
                let outer = {
                    let r = app.dyn_rect(idx).expect("fx window rect");
                    egui::Rect::from_min_size(egui::pos2(r[0], r[1]), egui::vec2(r[2], r[3]))
                };
                let tag = format!("{stem}-{label}-{wl}-top");
                let (n, pairs, partial) = report(&tag, &t, outer);
                assert!(n >= 8, "{tag}: ownership floor, got {n}");
                if pairs > 0 || partial > 0 {
                    failures.push(format!("{tag}: {pairs} glyph pairs, {partial} rect-partials"));
                }
                for _ in 0..30 {
                    meshes(&mut app, &ctx, sz, wheel(outer.center(), -120.0));
                }
                let t = settle(&mut app, &ctx, sz);
                let outer = {
                    let r = app.dyn_rect(idx).expect("fx window rect");
                    egui::Rect::from_min_size(egui::pos2(r[0], r[1]), egui::vec2(r[2], r[3]))
                };
                let tag = format!("{stem}-{label}-{wl}-bottom");
                let (n, pairs, partial) = report(&tag, &t, outer);
                assert!(n >= 4, "{tag}: ownership floor, got {n}");
                if pairs > 0 || partial > 0 {
                    failures.push(format!("{tag}: {pairs} glyph pairs, {partial} rect-partials"));
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "v1045 overlap failures (see the OVERLAP/PARTIAL dumps above): {failures:?}"
    );
}