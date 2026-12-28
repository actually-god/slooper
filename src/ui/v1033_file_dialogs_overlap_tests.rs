//! v1033 (card t_fefd1954, UI sweep dialogs-file-OVERLAP): pairwise overlap
//! sweep over the FIVE file-dialog surfaces — EXPORT, SAVE PROJECT, TRACK
//! TEMPLATES, LOAD PROJECT, Load-project (import slices) — at the three card
//! sizes (default 1440x853, 853 fold 853x600, minimum 560x380). Layout under
//! test = the v1031 header consolidation (PR #721). LOAD PROJECT is also
//! scrolled to each extreme (its project list is the surface's one ScrollArea;
//! the other four windows have no scroll area — recorded as N/A in evidence).
//!
//! Family (do not re-derive): v598 measurement law — compare PAINTED GLYPH
//! MESHES (galley.mesh_bounds translated), NEVER galley.rect (a wrapped label
//! in a horizontal row carries a leading-space indentation in its rect while
//! NOTHING painted overlaps). v1009 ownership — a galley is the float's OWN
//! content iff it paints when the float is open and NOT in the same isolated
//! app with the float closed (matched by text + rect within 0.5 px); siblings
//! isolated closed; host content open in BOTH frames drops out by construction.
//! Detector sabotage-proof (v1009 idiom): the pair counter must see an
//! injected overlap and must NOT see a disjoint pair, else the zero-pair pin
//! is vacuous.
//!
//! Extension for this card's "widgets, labels, handles or painted assets"
//! wording: the diff ALSO collects the float's own non-text Rect shapes
//! (widget backgrounds, separators, grips) and flags PARTIAL intersections —
//! two widget rects overlapping without either CONTAINING the other = a
//! widget-on-widget defect; containment (window chrome / a widget's own bg
//! stroke over its fill) is correct z-order and stays.
//!
//! Cross-window show-through is a separate, already-shipped family
//! (t_04f29349) — the sweep isolates each surface.

use super::tests::{headless_app as v1033_headless_raw, test_time};
use super::*;

/// Headless app with the null-audio boot event DRAINED. The null-audio
/// manager thread posts `Evt::Unavailable("null audio ...")` ASYNCHRONOUSLY;
/// under CI load it lands in the status text of whichever frame is running,
/// so the open app painted the status (top bar, overlapping the 560x380
/// EXPORT window title) while the closed baseline did not - the diff then
/// counted it as the float's OWN content (CI red 12-17, load-dependent).
/// Observe the event (bounded 10 s) so BOTH apps carry the same status.
fn v1033_app(tag: &str) -> App {
    let mut app = v1033_headless_raw(tag);
    let t0 = std::time::Instant::now();
    while !app.status.contains("null audio") && t0.elapsed() < std::time::Duration::from_secs(10) {
        while let Ok(evt) = app.backend.evt_rx.try_recv() {
            app.handle_evt(evt);
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(app.status.contains("null audio"), "boot Unavailable never arrived: {:?}", app.status);
    app
}

type V1033Galley = (String, egui::Rect, egui::Rect);
/// (fill-tag, absolute rect, clip) for the float's own non-text shapes.
type V1033Rect = (String, egui::Rect, egui::Rect);

const V1033_SIZES: [(&str, f32, f32); 3] = [
    ("default", 1440.0, 853.0),
    ("fold853", 853.0, 600.0),
    ("min", 560.0, 380.0),
];

/// One painted frame -> (painted glyph meshes, non-text shape rects), both
/// with their clip rects. v598 measurement law: mesh_bounds, never galley.rect.
fn v1033_shapes(
    app: &mut App,
    ctx: &egui::Context,
    screen: egui::Vec2,
    events: Vec<egui::Event>,
) -> (Vec<V1033Galley>, Vec<V1033Rect>) {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, screen)),
        time: Some(test_time()),
        events,
        ..Default::default()
    };
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    // The topbar status strip is WALL-CLOCK dependent (STATUS_TTL_S = 12 s:
    // fresh text -> idle summary). On a slow runner the open frame and its
    // same-seed baseline straddle the TTL and the strip text leaks into the
    // float's "own content" diff (CI: "starting..." <> LOAD PROJECT title at
    // load-min-bottom). Freeze it aged-out for every frame of the sweep.
    app.status_seen = app.status.clone();
    app.status_at = std::time::Instant::now() - std::time::Duration::from_secs(1200);
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
    let mut glyphs: Vec<V1033Galley> = Vec::new();
    let mut rects: Vec<V1033Rect> = Vec::new();
    for cs in &out.shapes {
        match &cs.shape {
            egui::epaint::Shape::Text(t) => {
                let mb = t.galley.mesh_bounds;
                if mb.is_negative() || (mb.max.x - mb.min.x) < 0.5 {
                    continue; // invisible text (empty hint etc.)
                }
                let r =
                    egui::Rect::from_min_max(t.pos + mb.min.to_vec2(), t.pos + mb.max.to_vec2());
                glyphs.push((t.galley.text().trim().to_string(), r, cs.clip_rect));
            }
            egui::epaint::Shape::Rect(cr) => {
                if cr.rect.width() < 0.5 || cr.rect.height() < 0.5 {
                    continue;
                }
                rects.push((
                    format!("rect:{:?}", cr.fill),
                    cr.rect,
                    cs.clip_rect,
                ));
            }
            _ => {}
        }
    }
    let prims = ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
    drop(prims);
    out.textures_delta.clear();
    (glyphs, rects)
}

fn v1033_settle(
    app: &mut App,
    ctx: &egui::Context,
    sz: egui::Vec2,
) -> (Vec<V1033Galley>, Vec<V1033Rect>) {
    let mut t = v1033_shapes(app, ctx, sz, vec![]);
    for _ in 0..3 {
        t = v1033_shapes(app, ctx, sz, vec![]);
    }
    t
}

fn v1033_wheel(p: egui::Pos2, dy: f32) -> Vec<egui::Event> {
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

/// Isolate the surface: close every sibling float AND every other file dialog
/// (cross-window show-through is the shipped family t_04f29349).
fn v1033_isolate(app: &mut App) {
    app.show_rack = false;
    app.show_binds = false;
    app.show_midi = false;
    app.show_mixer = false;
    app.show_settings = false;
    app.show_drums = false;
    app.show_export = false;
    app.show_save_prompt = false;
    app.show_load = false;
    app.show_tpl = false;
    app.show_load_opts = false;
}

/// The float's OWN content: open frame minus same-seed baseline frame with the
/// float closed (v1009 diff method). Glyphs match on text + rect; rect shapes
/// match on rect + fill tag.
pub(super) fn v1033_own(
    label: &str,
    sz: egui::Vec2,
    seed: &dyn Fn(&mut App),
    base: &dyn Fn(&mut App),
) -> (Vec<V1033Galley>, Vec<V1033Rect>) {
    let ctx = egui::Context::default();
    let mut closed = v1033_app(&format!("v1033c-{label}"));
    v1033_isolate(&mut closed);
    base(&mut closed);
    let (bg, br) = v1033_settle(&mut closed, &ctx, sz);
    let ctx2 = egui::Context::default();
    let mut open = v1033_app(&format!("v1033o-{label}"));
    v1033_isolate(&mut open);
    seed(&mut open);
    let (g, r) = v1033_settle(&mut open, &ctx2, sz);
    let own_g: Vec<V1033Galley> = g
        .into_iter()
        .filter(|(s, rr, _)| {
            !bg.iter()
                .any(|(bs, brr, _)| bs == s && (brr.min - rr.min).length() < 0.5 && (brr.max - rr.max).length() < 0.5)
        })
        .collect();
    let own_r: Vec<V1033Rect> = r
        .into_iter()
        .filter(|(tag, rr, _)| {
            !br.iter()
                .any(|(btag, brr, _)| btag == tag && (brr.min - rr.min).length() < 0.5 && (brr.max - rr.max).length() < 0.5)
        })
        .collect();
    (own_g, own_r)
}

/// Intersecting painted-glyph pairs among `own` (shrunk 0.5 px, v598/v1009
/// tolerance). Factored out so the detector itself is sabotage-proven.
fn v1033_pairs(own: &[V1033Galley]) -> usize {
    let mut pairs = 0;
    for i in 0..own.len() {
        for j in (i + 1)..own.len() {
            if own[i].1.shrink(0.5).intersects(own[j].1.shrink(0.5)) {
                pairs += 1;
            }
        }
    }
    pairs
}

/// PARTIAL-intersection pairs among the float's own widget rects: both rects
/// intersect (shrunk 0.5 px) and NEITHER contains the other. Containment =
/// chrome/z-order (window frame over a widget, a widget's bg stroke over its
/// fill) = correct, stays; a partial overlap = widget-on-widget defect.
/// FULLY TRANSPARENT rects (alpha 0 — the ScrollArea's scrollbar interaction
/// strips and the virtualized content rect) are interaction chrome, NOT
/// painted assets: egui floats the scrollbar OVER the content's right edge
/// (the LOAD list's 2px strip under the button ends is this idiom, at every
/// size), so they are excluded from the assert and printed as evidence.
/// Semi-transparent or opaque rects stay in — a visible widget over a widget
/// still fires.
fn v1033_partial(rects: &[V1033Rect]) -> Vec<(String, String, egui::Rect, egui::Rect)> {
    let mut out = Vec::new();
    for i in 0..rects.len() {
        for j in (i + 1)..rects.len() {
            let (ta, ra, _) = &rects[i];
            let (tb, rb, _) = &rects[j];
            if ta.ends_with("_00") || tb.ends_with("_00") {
                continue; // invisible interaction chrome
            }
            if ra.shrink(0.5).intersects(rb.shrink(0.5)) && !ra.contains_rect(*rb) && !rb.contains_rect(*ra) {
                out.push((ta.clone(), tb.clone(), *ra, *rb));
            }
        }
    }
    out
}

/// Detector sabotage proof (v1009 idiom): the glyph pair counter must see an
/// injected overlap and must NOT see a disjoint pair; the partial-rect
/// detector must flag a partial widget overlap but leave containment (z-order)
/// alone. Without this the zero-pair pin could pass vacuously.
#[test]
fn v1033_detectors_fire_and_stay_quiet() {
    let g = |x0: f32, y0: f32, x1: f32, y1: f32| {
        (
            "T".to_string(),
            egui::Rect::from_min_max(egui::pos2(x0, y0), egui::pos2(x1, y1)),
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(500.0, 500.0)),
        )
    };
    assert_eq!(v1033_pairs(&[g(0.0, 0.0, 50.0, 10.0), g(40.0, 2.0, 90.0, 12.0)]), 1, "glyph overlap must be seen");
    assert_eq!(v1033_pairs(&[g(0.0, 0.0, 50.0, 10.0), g(0.0, 40.0, 50.0, 50.0)]), 0, "disjoint glyphs must not be flagged");
    let r = |x0: f32, y0: f32, x1: f32, y1: f32| {
        (
            "rect:ff000000".to_string(),
            egui::Rect::from_min_max(egui::pos2(x0, y0), egui::pos2(x1, y1)),
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(500.0, 500.0)),
        )
    };
    // containment = z-order, must stay quiet
    assert!(v1033_partial(&[r(0.0, 0.0, 200.0, 100.0), r(10.0, 10.0, 60.0, 40.0)]).is_empty(), "contained widget = chrome, not a defect");
    // partial overlap = defect, must fire
    assert_eq!(v1033_partial(&[r(0.0, 0.0, 100.0, 40.0), r(80.0, 20.0, 180.0, 60.0)]).len(), 1, "partial widget overlap must be seen");
    // disjoint must stay quiet
    assert!(v1033_partial(&[r(0.0, 0.0, 40.0, 40.0), r(100.0, 100.0, 140.0, 140.0)]).is_empty(), "disjoint widgets must not be flagged");
    // transparent interaction chrome (alpha 0) stays excluded even when partial
    let t = (
        "rect:#00_00_00_00".to_string(),
        egui::Rect::from_min_max(egui::pos2(80.0, 20.0), egui::pos2(180.0, 60.0)),
        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(500.0, 500.0)),
    );
    assert!(v1033_partial(&[r(0.0, 0.0, 100.0, 40.0), t]).is_empty(), "transparent chrome must stay excluded");
}

/// Own-content clipping (v1009 idiom): judged on the float's OWN clip only —
/// the largest-area clip among its own glyphs. Galleys under another clip are
/// background content (evidence-only). Returns (owned, pairs, clipped,
/// partial-rect pairs, evidence lines).
fn v1033_survey(
    label: &str,
    sz: egui::Vec2,
    own: &(Vec<V1033Galley>, Vec<V1033Rect>),
) -> (usize, usize, usize, usize) {
    let (own_g, own_r) = own;
    // v598 law: only FULLY-PAINTED galleys are pair material — a galley cut
    // by its clip (a scroll-fold row half-visible at the ScrollArea edge) is
    // CUT at the clip boundary and cannot visually reach any other galley;
    // its mesh bleeding across the boundary is a tessellation artifact.
    // Fold/clipped galleys are printed as evidence and excluded from pairs.
    let vis: Vec<V1033Galley> = own_g
        .iter()
        .filter(|(_, r, c)| c.contains_rect(*r))
        .cloned()
        .collect();
    for (s, r, c) in own_g.iter().filter(|(_, r, c)| !c.contains_rect(*r)) {
        eprintln!(
            "v1033 FOLD-CLIP (evidence, excluded from pairs) {label} {sz:?}: {s:?} glyph {r:?} outside clip {c:?}"
        );
    }
    let pairs = v1033_pairs(&vis);
    for i in 0..vis.len() {
        for j in (i + 1)..vis.len() {
            let (sa, ra, _) = &vis[i];
            let (sb, rb, _) = &vis[j];
            if ra.shrink(0.5).intersects(rb.shrink(0.5)) {
                eprintln!("v1033 OVERLAP {label} {sz:?}: {sa:?} {ra:?} <> {sb:?} {rb:?}");
            }
        }
    }
    let own_clip = own_g
        .iter()
        .map(|(_, _, c)| *c)
        .max_by(|a, b| (a.width() * a.height()).partial_cmp(&(b.width() * b.height())).unwrap());
    let mut clipped = 0;
    for (s, r, c) in own_g {
        if Some(*c) != own_clip {
            if !c.contains_rect(*r) {
                eprintln!("v1033 BG-CLIP (evidence) {label} {sz:?}: {s:?} glyph {r:?} clip {c:?}");
            }
            continue;
        }
        if !c.contains_rect(*r) {
            clipped += 1;
            eprintln!("v1033 CLIPPED {label} {sz:?}: {s:?} glyph {r:?} outside clip {c:?}");
        }
    }
    let partial = v1033_partial(own_r);
    for (ta, tb, ra, rb) in &partial {
        eprintln!("v1033 PARTIAL-RECT {label} {sz:?}: {ta} {ra:?} <> {tb} {rb:?}");
    }
    let chrome = own_r.iter().filter(|(t, _, _)| t.ends_with("_00")).count();
    eprintln!(
        "v1033 {label} {sz:?}: {} owned galleys, {} overlap pairs, {} clipped, {} partial-rect pairs ({} transparent-chrome rects excluded)",
        own_g.len(),
        pairs,
        clipped,
        partial.len(),
        chrome
    );
    (own_g.len(), pairs, clipped, partial.len())
}

// ---------------------------------------------------------------------------
// Seeds (the v1031 pin family's seeds, extended for the sweep's variants)
// ---------------------------------------------------------------------------

fn v1033_projects_dir(tag: &str) -> std::path::PathBuf {
    let dir = crate::paths::data_dir().join(format!("v1033-{tag}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Seed-closure alias (clippy type_complexity: the raw
/// Vec<(&str, Box<dyn Fn(&mut App)>)> nests too deep for the lint).
type V1033Seed = Box<dyn Fn(&mut App)>;

/// EXPORT: (state label, seed). The conditional rows change the window height
/// — every state is swept.
fn v1033_export_states() -> Vec<(&'static str, V1033Seed)> {
    vec![
        (
            "default",
            Box::new(|app: &mut App| {
                app.export_path = "/tmp/v1033-out.wav".into();
                app.show_export = true;
            }),
        ),
        (
            "whole",
            Box::new(|app: &mut App| {
                app.export_path = "/tmp/v1033-out.wav".into();
                app.export_sel = false;
                app.export_whole = true;
                app.export_tracks = false;
                app.show_export = true;
            }),
        ),
        (
            "tracks",
            Box::new(|app: &mut App| {
                app.export_path = "/tmp/v1033-out".into();
                app.export_sel = false;
                app.export_whole = false;
                app.export_tracks = true;
                app.show_export = true;
            }),
        ),
        (
            "sel-empty",
            Box::new(|app: &mut App| {
                app.export_path = "/tmp/v1033-out.wav".into();
                app.export_sel = true;
                app.export_whole = false;
                app.export_tracks = false;
                app.show_export = true;
            }),
        ),
    ]
}

/// The baseline counterpart of a seed: identical state, float closed.
fn v1033_export_base(state: &str) -> V1033Seed {
    let state = state.to_string();
    Box::new(move |app: &mut App| {
        app.export_path = "/tmp/v1033-out.wav".into();
        match state.as_str() {
            "whole" => {
                app.export_sel = false;
                app.export_whole = true;
                app.export_tracks = false;
            }
            "tracks" => {
                app.export_sel = false;
                app.export_whole = false;
                app.export_tracks = true;
            }
            "sel-empty" => {
                app.export_sel = true;
                app.export_whole = false;
                app.export_tracks = false;
            }
            _ => {}
        }
        app.show_export = false;
    })
}

/// v1033 FIX pin (card t_fefd1954): the LOAD PROJECT folder footnote fits
/// the 560x380 minimum viewport. The fixed 340px ScrollArea cap used to push
/// title + list + footnote past the screen edge — the footnote's mesh was cut
/// 16px at the minimum size (run-4 evidence: glyph [22,377]-[382,396] outside
/// clip [17,1]-[435,380]). The adaptive cap sizes the list to the window's
/// remaining height; the footnote must now paint fully inside its own clip.
#[test]
fn v1033_load_footnote_fits_min_size() {
    let sz = egui::vec2(560.0, 380.0);
    let dir = v1033_projects_dir("footmin");
    for i in 0..16 {
        let mut app0 = v1033_app("v1033footseed");
        app0.project_dir = dir.to_string_lossy().into_owned();
        app0.do_save(&format!("v1033proj{i:02}"));
    }
    let mut app = v1033_app("v1033foot");
    v1033_isolate(&mut app);
    app.project_dir = dir.to_string_lossy().into_owned();
    app.show_load = true;
    let ctx = egui::Context::default();
    let t = v1033_settle(&mut app, &ctx, sz);
    let (ftext, foot, fclip) = t
        .0
        .iter()
        .rev()
        .find(|(s, _, _)| s.contains("v1033-footmin"))
        .unwrap_or_else(|| panic!("the folder footnote paints at 560x380"));
    assert!(
        fclip.contains_rect(*foot),
        "footnote {ftext:?} {foot:?} clipped outside its window clip {fclip:?} at 560x380 — \
         the fixed 340px ScrollArea cap regrew (v1033 fix: adaptive max_height)"
    );
    eprintln!("v1033 fix/load-min: footnote {foot:?} fully inside clip {fclip:?}");
}

/// v1033 ACCEPTANCE PIN (card t_fefd1954): the pairwise overlap sweep over the
/// five file-dialog surfaces at the three card sizes. Asserts (a) ownership is
/// alive — every surface owns a floor of galleys, so a silently empty diff can
/// never pass vacuously — and (b) ZERO own-content painted-glyph pairs overlap,
/// ZERO own-content glyphs clip outside their own clip, and ZERO partial
/// widget-rect intersections (containment = correct z-order, stays).
#[test]
fn v1033_file_dialogs_overlap_sweep() {
    for (sl, w, h) in V1033_SIZES {
        let sz = egui::vec2(w, h);

        // ---- EXPORT (four conditional-height states)
        for (state, seed) in v1033_export_states() {
            let base = v1033_export_base(state);
            let label = format!("export-{state}-{sl}");
            let (n, pairs, clipped, partial) =
                v1033_survey(&label, sz, &v1033_own(state, sz, seed.as_ref(), base.as_ref()));
            assert!(n >= 10, "{label}: ownership floor 10, got {n} (vacuous diff?)");
            assert_eq!(pairs, 0, "{label}: overlapping own-content glyphs");
            assert_eq!(clipped, 0, "{label}: own-content glyph clipped outside its clip");
            assert_eq!(partial, 0, "{label}: partial widget-rect intersections");
        }

        // ---- SAVE PROJECT
        {
            let label = format!("save-{sl}");
            let seed = |app: &mut App| {
                app.save_draft = "v1033-name".into();
                app.show_save_prompt = true;
            };
            let base = |app: &mut App| {
                app.save_draft = "v1033-name".into();
                app.show_save_prompt = false;
            };
            let (n, pairs, clipped, partial) =
                v1033_survey(&label, sz, &v1033_own("save", sz, &seed, &base));
            assert!(n >= 4, "{label}: ownership floor 4, got {n}");
            assert_eq!(pairs, 0, "{label}: overlapping own-content glyphs");
            assert_eq!(clipped, 0, "{label}: own-content glyph clipped outside its clip");
            assert_eq!(partial, 0, "{label}: partial widget-rect intersections");
        }

        // ---- TRACK TEMPLATES (empty + two saved templates: the preset-bar
        // rows paint under the names)
        for with_names in [false, true] {
            let label = format!(
                "templates-{}-{sl}",
                if with_names { "rows" } else { "empty" }
            );
            let dir = App::track_template_dir();
            let _ = std::fs::remove_dir_all(&dir);
            let seed = move |app: &mut App| {
                if with_names {
                    for nm in ["v1033-alpha", "v1033-beta"] {
                        app.tpl_name = nm.into();
                        app.track_template_save(0);
                    }
                }
                app.show_tpl = true;
                app.tpl_track = 0;
                app.tpl_name = "v1033-new".into();
            };
            let base = move |app: &mut App| {
                if with_names {
                    for nm in ["v1033-alpha", "v1033-beta"] {
                        app.tpl_name = nm.into();
                        app.track_template_save(0);
                    }
                }
                app.show_tpl = false;
                app.tpl_track = 0;
                app.tpl_name = "v1033-new".into();
            };
            let (n, pairs, clipped, partial) =
                v1033_survey(&label, sz, &v1033_own(&label, sz, &seed, &base));
            assert!(n >= 5, "{label}: ownership floor 5, got {n}");
            assert_eq!(pairs, 0, "{label}: overlapping own-content glyphs");
            assert_eq!(clipped, 0, "{label}: own-content glyph clipped outside its clip");
            assert_eq!(partial, 0, "{label}: partial widget-rect intersections");
        }

        // ---- LOAD PROJECT (16 projects overflow the 340px ScrollArea;
        // swept at the TOP and BOTTOM scroll extremes — v598 idiom)
        {
            let dir = v1033_projects_dir("load");
            for i in 0..16 {
                let mut app0 = v1033_app("v1033loadseed");
                app0.project_dir = dir.to_string_lossy().into_owned();
                app0.do_save(&format!("v1033proj{i:02}"));
            }
            let label = format!("load-{sl}");
            let seed = |app: &mut App| {
                app.project_dir = dir.to_string_lossy().into_owned();
                app.show_load = true;
            };
            let base = |app: &mut App| {
                app.project_dir = dir.to_string_lossy().into_owned();
                app.show_load = false;
            };
            let mut open = v1033_app("v1033load");
            v1033_isolate(&mut open);
            seed(&mut open);
            let ctx = egui::Context::default();
            let top = v1033_settle(&mut open, &ctx, sz);
            let title = top
                .0
                .iter()
                .find(|(s, _, _)| s == "LOAD PROJECT")
                .map(|(_, r, _)| *r)
                .expect("LOAD PROJECT title");
            if sl == "min" {
                // The list height adapts so the folder footnote stays on the
                // smallest screen (a fixed 340 px list pushed it off).
                let (_, foot, fclip) = top
                    .0
                    .iter()
                    .rev()
                    .find(|(s, _, _)| s.contains("v1033-load"))
                    .expect("the folder footnote paints");
                assert!(fclip.contains_rect(*foot), "{label}: footnote {foot:?} outside its clip {fclip:?}");
            }
            let (n, pairs, clipped, partial) =
                v1033_survey(&format!("{label}-top"), sz, &v1033_own(&label, sz, &seed, &base));
            assert!(n >= 12, "{label}-top: ownership floor 12, got {n}");
            assert_eq!(pairs, 0, "{label}-top: overlapping own-content glyphs");
            assert_eq!(clipped, 0, "{label}-top: own-content glyph clipped outside its clip");
            assert_eq!(partial, 0, "{label}-top: partial widget-rect intersections");
            // bottom extreme: over-scroll the list (v598 idiom — egui clamps
            // at the extreme, so 40 x -60 lines always lands on the bottom)
            let wheel_at = egui::pos2(title.center().x, title.max.y + 120.0);
            for _ in 0..40 {
                let ev = v1033_wheel(wheel_at, -60.0);
                v1033_shapes(&mut open, &ctx, sz, ev);
            }
            let bottom_g = {
                let t = v1033_settle(&mut open, &ctx, sz);
                // recompute own vs the same baseline
                let ctx2 = egui::Context::default();
                let mut closed = v1033_app("v1033loadc");
                v1033_isolate(&mut closed);
                base(&mut closed);
                let (bg, _) = v1033_settle(&mut closed, &ctx2, sz);
                t.0.into_iter()
                    .filter(|(s, r, _)| {
                        !bg.iter().any(|(bs, brr, _)| {
                            bs == s && (brr.min - r.min).length() < 0.5 && (brr.max - r.max).length() < 0.5
                        })
                    })
                    .collect::<Vec<V1033Galley>>()
            };
            // same fold-clip law: only fully-painted galleys are pair material
            let vis_b: Vec<V1033Galley> = bottom_g
                .iter()
                .filter(|(_, r, c)| c.contains_rect(*r))
                .cloned()
                .collect();
            for (s, r, c) in bottom_g.iter().filter(|(_, r, c)| !c.contains_rect(*r)) {
                eprintln!(
                    "v1033 FOLD-CLIP (evidence, excluded from pairs) {label}-bottom {sz:?}: {s:?} glyph {r:?} outside clip {c:?}"
                );
            }
            let pairs = v1033_pairs(&vis_b);
            for i in 0..vis_b.len() {
                for j in (i + 1)..vis_b.len() {
                    let (sa, ra, _) = &vis_b[i];
                    let (sb, rb, _) = &vis_b[j];
                    if ra.shrink(0.5).intersects(rb.shrink(0.5)) {
                        eprintln!("v1033 OVERLAP {label}-bottom {sz:?}: {sa:?} {ra:?} <> {sb:?} {rb:?}");
                    }
                }
            }
            assert_eq!(pairs, 0, "{label}-bottom: overlapping own-content glyphs at the scroll extreme");
        }

        // ---- Load project (import slices): the tallest variant carries the
        // conditional binding note (a saved project WITH value binds).
        {
            let dir = v1033_projects_dir("slices");
            let mk = |target: &str, ty: u8, d1: u8, kind: u8| crate::config::ValueBind {
                target: target.into(),
                track: 0,
                bind: MidiBind { ty, ch: 0, d1 },
                kind,
                lo: 0,
                hi: 127,
            };
            let mut app0 = v1033_app("v1033slicessave");
            app0.project_dir = dir.to_string_lossy().into_owned();
            app0.value_binds.push(mk("track.vol", 1, 5, 0));
            app0.value_binds.push(mk("track.mute", 1, 20, 1));
            app0.do_save("v1033opt");
            let p = crate::project::project_path(&dir, "v1033opt");
            let label = format!("slices-{sl}");
            let seed = |app: &mut App| {
                app.project_dir = dir.to_string_lossy().into_owned();
                app.start_project_load(&p);
            };
            let base = |app: &mut App| {
                app.project_dir = dir.to_string_lossy().into_owned();
                app.start_project_load(&p);
                app.show_load_opts = false;
            };
            let (n, pairs, clipped, partial) =
                v1033_survey(&label, sz, &v1033_own(&label, sz, &seed, &base));
            assert!(n >= 10, "{label}: ownership floor 10, got {n}");
            assert_eq!(pairs, 0, "{label}: overlapping own-content glyphs");
            assert_eq!(clipped, 0, "{label}: own-content glyph clipped outside its clip");
            assert_eq!(partial, 0, "{label}: partial widget-rect intersections");
        }
    }
}