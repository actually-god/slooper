//! v1032 (card t_60f958bf, UI sweep panels-overlap): pairwise overlap sweep over
//! the FX CHAIN window, the SYNTHS picker and the ASSET RACK at three sizes —
//! default (1440x853), 853 fold, minimum (560x380 screen / 240 px-wide float
//! floor) — scrolled to both extremes. Comparison is on PAINTED GLYPH MESHES
//! (galley.mesh_bounds in absolute coords), never galley.rect (a wrapped label
//! carries a leading-space indentation: see the v598 measurement law).
//! Ownership: a galley belongs to the surface iff its clip rect lies inside the
//! surface's outer rect (cross-window show-through is the shipped t_04f29349
//! family, not this card).
use super::tests::{frame, headless_app, test_time};
use super::*;

type G = (String, egui::Rect, egui::Rect);

fn meshes(app: &mut App, ctx: &egui::Context, sz: egui::Vec2, events: Vec<egui::Event>) -> Vec<G> {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, sz)),
        time: Some(test_time()),
        events,
        ..Default::default()
    };
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
    let v: Vec<G> = out
        .shapes
        .iter()
        .filter_map(|cs| match &cs.shape {
            egui::epaint::Shape::Text(t) => {
                let mb = t.galley.mesh_bounds;
                if mb.is_negative() || (mb.max.x - mb.min.x) < 0.5 {
                    return None;
                }
                let r = egui::Rect::from_min_max(t.pos + mb.min.to_vec2(), t.pos + mb.max.to_vec2());
                // VISIBLE glyphs only: a row half-scrolled under a ScrollArea
                // fold paints (egui emits the shape) but is clipped away.
                let vis = r.intersect(cs.clip_rect);
                if vis.is_negative() || vis.width() < 0.5 || vis.height() < 0.5 {
                    return None;
                }
                Some((t.galley.text().trim().to_string(), vis, cs.clip_rect))
            }
            _ => None,
        })
        .collect();
    let prims = ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
    drop(prims);
    out.textures_delta.clear();
    v
}

fn settle(app: &mut App, ctx: &egui::Context, sz: egui::Vec2) -> Vec<G> {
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

/// Owned galleys of one surface + (overlap pair count); evidence on stderr.
fn report(tag: &str, t: &[G], outer: egui::Rect) -> (usize, usize) {
    report_ex(tag, t, outer, &[])
}

/// `bg`: galleys that paint with the surface CLOSED (the main GUI under a
/// float) - never the surface's own (v1071: a scrolled chain body now leaves
/// the mixer strip's header galleys inside its rect).
fn report_ex(tag: &str, t: &[G], outer: egui::Rect, bg: &[G]) -> (usize, usize) {
    // v1071 (card t_6011f1f7): the chain body now scrolls, so a float parked
    // at a small size no longer pushes the MAIN GUI's mixer-strip galleys out
    // of its rect; galleys that ALSO paint with the surface closed (`bg`,
    // identical text+rect+clip) are the main GUI's, never the surface's own.
    let owned: Vec<&G> = t
        .iter()
        .filter(|(s, r, c)| outer.contains_rect(*c) && !bg.iter().any(|(bs, br, bc)| bs == s && br == r && bc == c))
        .collect();
    let mut pairs = 0;
    let own: Vec<&G> = owned.clone();
    for i in 0..own.len() {
        for j in (i + 1)..own.len() {
            let (sa, ra, _) = own[i];
            let (sb, rb, _) = own[j];
            if ra.shrink(0.5).intersects(rb.shrink(0.5)) {
                pairs += 1;
                eprintln!("v1032 OVERLAP {tag}: {sa:?} {ra:?} <> {sb:?} {rb:?}");
            }
        }
    }
    eprintln!("v1032 {tag}: {} owned galleys, {pairs} overlap pairs, outer {outer:?}", owned.len());
    (owned.len(), pairs)
}

fn fake_vsti() -> crate::vsthost::VstEntry {
    crate::vsthost::VstEntry {
        path: std::path::PathBuf::from("/nonexistent/a-very-long-plugin-instrument-name-that-overflows-the-row.vst3"),
        kind: crate::vsthost::VstKind::V3,
        plugin_id: None,
        name: "A Very Long Plugin Instrument Name That Overflows The Row".into(),
        vendor: "nosoft".into(),
        instrument: true,
        error: None,
    }
}

fn dyn_outer(app: &App, kind: DynKind) -> egui::Rect {
    let w = app.dyn_wins.iter().find(|w| w.kind == kind).expect("dyn window registered");
    egui::Rect::from_min_size(
        egui::pos2(w.rect[0], w.rect[1]),
        egui::vec2(w.rect[2], w.rect[3]),
    )
}

const SIZES: [(&str, f32, f32); 3] =
    [("default", 1440.0, 853.0), ("fold853", 853.0, 600.0), ("min", 560.0, 380.0)];

fn chain_rows() -> Vec<ChainRow> {
    let mut rows = Vec::new();
    for stem in ["reverb", "delay", "compressor", "eq", "chorus", "a-very-long-user-effect-script-name-that-overflows", "tremolo", "limiter"] {
        rows.push(ChainRow::Script { stem: stem.into(), params: Vec::new(), bypass: stem == "delay", sc_srcs: 0, sc_duck_amount: 0.0 });
    }
    rows
}

#[test]
fn v1032_chain_window_overlap_sweep() {
    for (label, w, h) in SIZES {
        for (wl, ww) in [("win-default", 0.0f32), ("win-floor", 240.0)] {
            for bus in [0usize, FX_MASTER] {
                let mut app = headless_app("v1032chain");
                let ctx = egui::Context::default();
                app.vst_scanned = true;
                if bus == FX_MASTER {
                    app.master_fx_rows = chain_rows();
                } else {
                    app.fx_rows[0] = chain_rows();
                }
                app.fx_window = Some(bus);
                let sz = egui::vec2(w, h);
                let t = settle(&mut app, &ctx, sz);
                let _ = t;
                let kind = DynKind::Chain(bus);
                if ww > 0.0 {
                    let idx = 4 + app.dyn_wins.iter().position(|d| d.kind == kind).unwrap();
                    let r = app.dyn_wins[idx - 4].rect;
                    app.request_float_rect(idx, [r[0], r[1], ww, r[3]]);
                }
                let t = settle(&mut app, &ctx, sz);
                let outer = dyn_outer(&app, kind);
                let bg = {
                    let mut bgapp = headless_app("v1032chainbg");
                    let bgctx = egui::Context::default();
                    bgapp.vst_scanned = true;
                    settle(&mut bgapp, &bgctx, sz)
                };
                let tag = format!("chain{bus}-{label}-{wl}-top");
                let (n, pairs) = report_ex(&tag, &t, outer, &bg);
                assert!(n >= 12, "{tag}: ownership floor, got {n}");
                assert_eq!(pairs, 0, "{tag}: overlapping painted glyphs");
                for _ in 0..30 {
                    meshes(&mut app, &ctx, sz, wheel(outer.center(), -60.0));
                }
                let t = settle(&mut app, &ctx, sz);
                let tag = format!("chain{bus}-{label}-{wl}-bottom");
                let (n, pairs) = report_ex(&tag, &t, dyn_outer(&app, kind), &bg);
                assert!(n >= 8, "{tag}: ownership floor, got {n}");
                assert_eq!(pairs, 0, "{tag}: overlapping painted glyphs");
            }
        }
    }
}

#[test]
fn v1032_synth_picker_overlap_sweep() {
    for (label, w, h) in SIZES {
        for (wl, ww) in [("win-default", 0.0f32), ("win-floor", 240.0)] {
            let mut app = headless_app("v1032synth");
            let ctx = egui::Context::default();
            app.vst_scanned = true;
            app.vst_scan = (0..12).map(|_| fake_vsti()).collect();
            app.synth_pick = Some(0);
            let sz = egui::vec2(w, h);
            settle(&mut app, &ctx, sz);
            let kind = DynKind::Synths(0);
            if ww > 0.0 {
                let idx = 4 + app.dyn_wins.iter().position(|d| d.kind == kind).unwrap();
                let r = app.dyn_wins[idx - 4].rect;
                app.request_float_rect(idx, [r[0], r[1], ww, r[3]]);
            }
            let t = settle(&mut app, &ctx, sz);
            let outer = dyn_outer(&app, kind);
            let tag = format!("synth-{label}-{wl}-top");
            let (n, pairs) = report(&tag, &t, outer);
            assert!(n >= 8, "{tag}: ownership floor, got {n}");
            assert_eq!(pairs, 0, "{tag}: overlapping painted glyphs");
            for _ in 0..30 {
                meshes(&mut app, &ctx, sz, wheel(outer.center(), -60.0));
            }
            let t = settle(&mut app, &ctx, sz);
            let tag = format!("synth-{label}-{wl}-bottom");
            let (n, pairs) = report(&tag, &t, dyn_outer(&app, kind));
            assert!(n >= 4, "{tag}: ownership floor, got {n}");
            assert_eq!(pairs, 0, "{tag}: overlapping painted glyphs");
        }
    }
}

#[test]
fn v1032_asset_rack_overlap_sweep() {
    let dir = std::env::temp_dir().join("slooper-v1032-rack");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("drums").join("kicks")).unwrap();
    for f in ["a-very-long-sample-file-name-that-overflows-the-rack-row-width.wav", "snare.wav", "kick.wav"] {
        std::fs::write(dir.join("drums").join(f), b"x").unwrap();
    }
    std::fs::write(dir.join("drums").join("kicks").join("k1.wav"), b"x").unwrap();
    std::fs::write(dir.join("loop.mid"), b"x").unwrap();
    for (label, w, h) in SIZES {
        let mut app = headless_app("v1032rack");
        let ctx = egui::Context::default();
        app.rack.clear();
        let mut f = RackFolder::new(dir.to_string_lossy().into_owned());
        f.rescan();
        app.rack.push(f);
        app.rack_files_gen = app.rack_files_gen.wrapping_add(1);
        // A long-named PROJECT asset (pinned section row, same badge seam).
        let pa = crate::assets::Asset::audio(
            app.assets.len() as u32,
            "a-very-long-project-asset-take-name-that-overflows-the-rack-row-width".into(),
            std::path::PathBuf::from("/nonexistent/proj-take.wav"),
            Arc::from(vec![0.0f32; 16]),
            true,
        );
        app.assets.push(pa.mark_project());
        app.show_rack = true;
        let sz = egui::vec2(w, h);
        let t = settle(&mut app, &ctx, sz);
        let r = app.dock_rects[0];
        let r = if r[2] > 8.0 { r } else { app.side_wins.rack };
        let outer = egui::Rect::from_min_size(egui::pos2(r[0], r[1]), egui::vec2(r[2], r[3]));
        let tag = format!("rack-{label}-top");
        let (n, pairs) = report(&tag, &t, outer);
        assert!(n >= 8, "{tag}: ownership floor, got {n}");
        assert_eq!(pairs, 0, "{tag}: overlapping painted glyphs");
        for _ in 0..30 {
            meshes(&mut app, &ctx, sz, wheel(outer.center(), -60.0));
        }
        let t = settle(&mut app, &ctx, sz);
        let tag = format!("rack-{label}-bottom");
        let (n, pairs) = report(&tag, &t, outer);
        assert!(n >= 3, "{tag}: ownership floor, got {n}");
        assert_eq!(pairs, 0, "{tag}: overlapping painted glyphs");
    }
    let _ = std::fs::remove_dir_all(&dir);
    let _ = frame; // keep the shared import honest
}
