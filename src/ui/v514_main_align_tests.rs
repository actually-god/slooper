//! v514 (card t_55dce0d5, UI sweep main-align): the main GUI's row groups
//! share one centre line and one control height. Laws 6/7/10 of the UI
//! doctrine - tokens live in `kit.rs` (TB_BTN_H, CLIP_ROW_H, CLIP_SLIDER_H).
//!
//! Row groups (measured at 1440x853, y of the centre line, before -> after):
//!  * top bar toggles   METRO/LOOP REC/COUNT-IN btn h 20; centre 24.38
//!  * grid toolbar      split/zoom/skip centre 61.5 -> 61.0 (= every other cell)
//!  * clip props strip  centres 83.0/84.0/84.5/84.75/83.88 (spread 1.75) -> 82.00 x5 (spread 0)
use super::*;

/// Painted text galleys + rect shapes of one frame.
struct Shot {
    text: Vec<(String, egui::Rect)>,
    rects: Vec<egui::Rect>,
}

fn shoot(app: &mut App, ctx: &egui::Context, w: f32, h: f32) -> Shot {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w, h))),
        time: Some(1.0 + ctx.cumulative_pass_nr() as f64 / 64.0),
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
    let mut s = Shot { text: Vec::new(), rects: Vec::new() };
    for cs in &out.shapes {
        match &cs.shape {
            egui::epaint::Shape::Text(t) => {
                let r = t.galley.rect.translate(t.pos.to_vec2());
                s.text.push((t.galley.text().to_string(), r));
            }
            egui::epaint::Shape::Rect(r) => s.rects.push(r.rect),
            _ => {}
        }
    }
    let _ = ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
    out.textures_delta.clear();
    s
}

/// Fresh app on the canvas-only layout, one selected audio clip so the
/// clip-props strip paints.
fn aligned_app(tag: &str) -> (App, egui::Context) {
    let mut app = headless_app(tag);
    let ctx = egui::Context::default();
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    app.show_rack = false;
    app.show_midi = false;
    app.show_binds = false;
    // One frame first so the dock layout initialises, THEN hide every window
    // (hiding before frame 1 is overridden by the first-run layout).
    shoot(&mut app, &ctx, 1440.0, 853.0);
    for i in 0..win_count(&app) {
        set_visible(&mut app, i, false);
    }
    let data: std::sync::Arc<[f32]> = vec![0.25f32; 96_000].into();
    let a = app.assets.len() as u32;
    app.assets.push(crate::assets::Asset::audio(
        a,
        "sine".into(),
        std::path::PathBuf::from("/tmp/v514-sine.wav"),
        data,
        false,
    ));
    app.arr.insert(0, 0, Clip::new(a, 0));
    app.select_one((0, 0, 0));
    (app, ctx)
}

fn cy(s: &Shot, name: &str) -> Option<f32> {
    s.text.iter().find(|(t, _)| t == name).map(|(_, r)| r.center().y)
}

/// Centre-line spread of the named galleys that are painted; with `full`
/// every one of them must be.
fn spread(s: &Shot, names: &[&str], full: bool, label: &str) -> f32 {
    let ys: Vec<f32> = names.iter().filter_map(|n| cy(s, n)).collect();
    if full {
        assert_eq!(ys.len(), names.len(), "{label}: every group member paints: {names:?}");
    }
    if ys.len() < 2 {
        return 0.0;
    }
    let mx = ys.iter().cloned().fold(f32::MIN, f32::max);
    let mn = ys.iter().cloned().fold(f32::MAX, f32::min);
    mx - mn
}

/// Smallest painted rect that contains the galley (the widget frame).
fn frame_of(s: &Shot, name: &str) -> egui::Rect {
    let g = s.text.iter().find(|(t, _)| t == name).unwrap_or_else(|| panic!("{name} not painted")).1;
    s.rects
        .iter()
        .copied()
        .filter(|r| r.contains_rect(g) && r.height() < 40.0 && r.width() > g.width())
        .min_by(|a, b| a.area().total_cmp(&b.area()))
        .unwrap_or_else(|| panic!("no frame around {name}"))
}

/// Non-empty galleys of one visual row never overprint each other.
fn assert_no_row_overlap(s: &Shot, y_lo: f32, y_hi: f32, label: &str) {
    let mut row: Vec<&(String, egui::Rect)> = s
        .text
        .iter()
        .filter(|(t, r)| !t.is_empty() && r.center().y >= y_lo && r.center().y <= y_hi && r.width() > 0.5)
        .collect();
    row.sort_by(|a, b| a.1.min.x.total_cmp(&b.1.min.x));
    for w in row.windows(2) {
        assert!(
            w[0].1.max.x <= w[1].1.min.x + 0.5,
            "{label}: {:?} ({:?}) overprints {:?} ({:?})",
            w[0].0,
            w[0].1,
            w[1].0,
            w[1].1
        );
    }
}

const TOP: [&str; 5] = ["PLAY", "METRO", "LOOP REC", "COUNT-IN", "bpm"];
const TOOLBAR: [&str; 10] = [
    "Automation", "MIX", "\u{266b} Piano roll", "grid:", "auto-quantize new recordings", "quantize",
    "snap", "loop", "current longest", "zoom",
];
// The fades' small captions sit on the text baseline (kit::caption), so their
// cells are read by what the boxes and pickers paint.
const STRIP: [&str; 7] = ["sine \u{b7} 2.00s", "Edit sample", "gain", " %", "curve: sine", "reset", "Play from playhead"];

/// Every row group shares ONE centre line (<=1 px) at the default, 853 and
/// minimum (780) sizes; the top-bar toggle frames share ONE height; nothing
/// in a row overprints its neighbour.
#[test]
fn v514_main_rows_share_one_centre_line() {
    let (mut app, ctx) = aligned_app("v514rows");
    app.arr.tracks[0].lanes[0].clips[0].gain = 0.5; // the reset button paints
    for (w, h, full) in [(1440.0, 853.0, true), (853.0, 853.0, false), (780.0, 480.0, false)] {
        for _ in 0..5 {
            shoot(&mut app, &ctx, w, h);
        }
        let s = shoot(&mut app, &ctx, w, h);
        let label = format!("{w}x{h}");
        let top_sp = spread(&s, &TOP, full, &label);
        assert!(top_sp <= 1.0, "{label}: top-bar spread {top_sp}");
        let tb_sp = spread(&s, &TOOLBAR, full, &label);
        assert!(tb_sp <= 1.0, "{label}: toolbar spread {tb_sp}");
        // The strip wraps at narrower widths: every wrapped line has its own.
        let mut ys: Vec<f32> = STRIP.iter().filter_map(|n| cy(&s, n)).collect();
        if w >= 1000.0 {
            assert_eq!(ys.len(), STRIP.len(), "{label}: every group member paints: {STRIP:?}");
        }
        ys.sort_by(f32::total_cmp);
        for line in ys.chunk_by(|a, b| b - a < crate::kit::CLIP_ROW_H / 2.0) {
            let st_sp = line[line.len() - 1] - line[0];
            assert!(st_sp <= 1.0, "{label}: clip strip spread {st_sp}");
        }
        if let (Some(g), Some(f)) = (cy(&s, "gain"), cy(&s, " %")) {
            let rails: Vec<egui::Rect> = s
                .rects
                .iter()
                .copied()
                .filter(|r| {
                    (r.height() - 8.0).abs() < 0.1
                        && (r.width() - 100.0).abs() < 0.1
                        && (r.center().y - g).abs() < crate::kit::CLIP_ROW_H / 2.0
                })
                .collect();
            assert!(!rails.is_empty(), "{label}: slider rails painted");
            for r in &rails {
                assert!(
                    (r.center().y - g).abs() <= 1.0 && (r.center().y - f).abs() <= 1.0,
                    "{label}: rail {r:?} vs labels {g}/{f}"
                );
            }
        }
        if full {
            let play = cy(&s, "PLAY").unwrap();
            for n in ["METRO", "LOOP REC", "COUNT-IN"] {
                let fr = frame_of(&s, n);
                assert!(
                    (fr.height() - crate::kit::TB_BTN_H).abs() < 0.6,
                    "{label}: {n} frame h {} != TB_BTN_H",
                    fr.height()
                );
                assert!((fr.center().y - play).abs() <= 1.0, "{label}: {n} centre off the PLAY line");
            }
        }
        assert_no_row_overlap(&s, 16.0, 34.0, &format!("{label} top bar"));
        // The action strip can push clip props down at narrow widths.
        // Anchor the overlap scan to each row's own painted centre.
        for (anchor, name) in [("Automation", "toolbar"), ("gain", "clip strip")] {
            if let Some(y) = cy(&s, anchor) {
                let half = crate::kit::CLIP_ROW_H / 2.0;
                assert_no_row_overlap(&s, y - half, y + half, &format!("{label} {name}"));
            }
        }
    }
}

/// The grid controls still align to one line after Skip and Split moved out.
/// The separate action strip's reflow is pinned by v1101.
#[test]
fn v514_toolbar_cluster_has_no_half_pixel_bias() {
    let (mut app, ctx) = aligned_app("v514bias");
    for _ in 0..5 {
        shoot(&mut app, &ctx, 1440.0, 853.0);
    }
    let s = shoot(&mut app, &ctx, 1440.0, 853.0);
    let line = cy(&s, "Automation").unwrap();
    for n in ["zoom", "loop", "snap", "quantize"] {
        assert!((cy(&s, n).unwrap() - line).abs() < 0.1, "{n}: {} vs {line}", cy(&s, n).unwrap());
    }
}

/// Source/token completeness: the three seams stay on their shared
/// constants (concat-split needles so this file never matches itself).
#[test]
fn v514_main_align_completeness_audit() {
    assert_eq!(crate::kit::CLIP_ROW_H, 18.0);
    assert_eq!(crate::kit::CLIP_SLIDER_H, crate::kit::CLIP_ROW_H, "slider cell == strip row");
    let src = crate::ui::ui_src();
    let prod = &src[..src.find("\nmod tests").expect("mod tests anchor")];
    let active = |needle: &str| {
        prod.lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .any(|l| l.contains(needle))
    };
    for needle in [
        concat!("ui.set_row_height(crate::kit::", "CLIP_ROW_H)"),
        concat!("[crate::kit::TB_TOGGLE_W, crate::kit::", "TB_BTN_H]"),
        concat!("egui::vec2(22.0, ui.spacing().", "interact_size.y)"),
    ] {
        assert!(active(needle), "alignment seam lost: {needle}");
    }
    for needle in [concat!("egui::vec2(22.0", ", 19.0)"), concat!("TB_TOGGLE_WIDE_W", ", 0.0)")] {
        assert!(!active(needle), "retired literal back: {needle}");
    }
}
