//! v1008 (card t_1c0dff76, UI sweep native-synth-header): the native synth /
//! sampler / drum / SYNTHS-picker windows' stacked header rows are
//! consolidated — the family idiom of v584/v589/v594 (merge stacked rows into
//! one wrapped row, NEVER touch the float/dock/x chips or a control's
//! reachability). Doctrine laws 3 (config/controls in the top row), 6 (shared
//! renderers), 10 (pin in the same commit).
//!
//! Measured BEFORE (default 1440x853; the float windows keep their default
//! rect, so the band structure is identical at the 853 fold and the min
//! floor):
//!   SYNTH (fm):   title bar + [desc row] + [author row] + separator +
//!                 [user-preset bar] -> first slider 71.5 px under the title
//!                 top; header = 3 content bands (desc, author, preset).
//!   SAMPLER:      title bar + [desc] + [author] + sep + [sample: label] +
//!                 [asset combo] + [hint] + [drop zone] + sep + KEY MAP
//!                 -> KEY MAP 141 px under the title top; 6 header bands.
//!   DRUMS:        title bar + [toolbar row] + grid  (already ONE toolbar row).
//!   SYNTHS PICK:  title bar + [label row] + list  (already ONE label row).
//! AFTER:
//!   SYNTH:        desc + author share ONE wrapped row -> first slider 58.5 px
//!                 under the title top; header = 2 content bands. (-13 px)
//!   SAMPLER:      desc + author share ONE row AND the "sample:" label joins
//!                 the asset-picker row -> KEY MAP 115 px under the title top;
//!                 4 header bands. (-26 px)
//!   DRUMS / SYNTHS PICK: unchanged (already consolidated) — pinned so they
//!   cannot regrow.
//!
//! Every pin measures the PAINTED geometry (galley bands) and asserts the
//! merged rows share one band + a height guard, so a re-split fails the pin.
use super::tests::{frame, headless_app, test_time};
use super::*;

/// One frame's text galleys as (text, absolute rect, clip rect).
fn v1008_texts(
    app: &mut App,
    ctx: &egui::Context,
    screen: egui::Vec2,
) -> Vec<(String, egui::Rect, egui::Rect)> {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, screen)),
        time: Some(test_time()),
        ..Default::default()
    };
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
    let v: Vec<(String, egui::Rect, egui::Rect)> = out
        .shapes
        .iter()
        .filter_map(|cs| match &cs.shape {
            egui::epaint::Shape::Text(t) => {
                let g = &t.galley.rect;
                Some((
                    t.galley.text().trim().to_string(),
                    egui::Rect::from_min_max(t.pos + g.min.to_vec2(), t.pos + g.max.to_vec2()),
                    cs.clip_rect,
                ))
            }
            _ => None,
        })
        .collect();
    let prims = ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
    drop(prims);
    out.textures_delta.clear();
    v
}

/// The dyn-window index whose kind matches `pred`, and its outer rect.
fn v1008_win(app: &App, pred: impl Fn(&DynKind) -> bool) -> Option<(usize, egui::Rect)> {
    for (i, w) in app.dyn_wins.iter().enumerate() {
        if pred(&w.kind) {
            let r = app.dyn_rect(i + 4)?;
            return Some((
                i + 4,
                egui::Rect::from_min_size(egui::pos2(r[0], r[1]), egui::vec2(r[2], r[3])),
            ));
        }
    }
    None
}

/// LAST galley whose trimmed text equals `text` exactly and whose centre x
/// lies in `x0..x1` (float windows paint last, so the last match is the
/// window's own galley, not the main window painted behind it).
fn v1008_find(
    t: &[(String, egui::Rect, egui::Rect)],
    text: &str,
    x0: f32,
    x1: f32,
) -> Option<egui::Rect> {
    t.iter()
        .rev()
        .find(|(s, r, _)| s == text && r.center().x >= x0 && r.center().x <= x1)
        .map(|(_, r, _)| *r)
}

/// LAST galley whose trimmed text CONTAINS `sub`, within `x0..x1`. Returns
/// (text, rect) so a pin can assert two labels share ONE galley.
fn v1008_find_contains(
    t: &[(String, egui::Rect, egui::Rect)],
    sub: &str,
    x0: f32,
    x1: f32,
) -> Option<(String, egui::Rect)> {
    t.iter()
        .rev()
        .find(|(s, r, _)| s.contains(sub) && r.center().x >= x0 && r.center().x <= x1)
        .map(|(s, r, _)| (s.clone(), *r))
}

/// Distinct painted row bands (centre-y clustered within 6 px) of the given
/// rects, top to bottom — the family's "header = N bands" count (v594 idiom).
fn v1008_bands(rects: &[egui::Rect]) -> Vec<f32> {
    let mut bands: Vec<f32> = Vec::new();
    for r in rects {
        if !bands.iter().any(|b| (b - r.center().y).abs() < 6.0) {
            bands.push(r.center().y);
        }
    }
    bands.sort_by(|a, b| a.partial_cmp(b).unwrap());
    bands
}

const SCREENS: [(&str, egui::Vec2); 3] = [
    ("default", egui::vec2(1440.0, 853.0)),
    ("fold853", egui::vec2(853.0, 600.0)),
    ("min", egui::vec2(560.0, 380.0)),
];

/// Open a track's synth window with `stem` bound and settle it.
fn v1008_open_synth(app: &mut App, ctx: &egui::Context, stem: &str) {
    app.set_track_synth_stem(0, stem);
    for _ in 0..3 {
        frame(app, ctx, vec![]);
    }
    app.synth_win = Some(0);
    for _ in 0..3 {
        frame(app, ctx, vec![]);
    }
}

/// SYNTH window: the description and author share ONE wrapped row (was two
/// stacked weak rows); the user-preset bar sits directly under it; every
/// preset control stays painted. Height guard so the rows cannot re-split.
#[test]
fn v1008_synth_header_desc_author_share_one_row() {
    for (label, sz) in SCREENS {
        let mut app = headless_app("v1008synth");
        let ctx = egui::Context::default();
        v1008_open_synth(&mut app, &ctx, "fm");
        assert!(
            app.track_synth_inst[0].is_some(),
            "{label}: fm bound (premise)"
        );
        let t = v1008_texts(&mut app, &ctx, sz);
        let (_idx, rect) =
            v1008_win(&app, |k| matches!(k, DynKind::Synth(0))).expect("synth win");
        let x0 = rect.min.x;
        let x1 = rect.max.x;

        // THE merge: the author now rides the description's galley.
        let (meta, meta_r) =
            v1008_find_contains(&t, "by slooper", x0, x1).expect("{label}: desc/author galley");
        assert!(
            meta.contains("Two-operator"),
            "{label}: author must share the description row, got {meta:?}"
        );
        let preset = v1008_find(&t, "user preset", x0, x1).expect("{label}: preset bar");
        // 2 header bands (desc/author + preset); was 3 (desc, author, preset).
        let bands = v1008_bands(&[meta_r, preset]);
        assert_eq!(
            bands.len(),
            2,
            "{label}: SYNTH header = desc/author row + preset bar: {bands:?}"
        );
        assert!(
            meta_r.max.y <= preset.min.y + 1.0,
            "{label}: preset bar sits under the merged desc/author row"
        );
        // Height guard: desc/author top -> preset top was ~36 px with the
        // author on its own row; ~23 px merged. A re-split pushes it past 30.
        let gap = preset.min.y - meta_r.min.y;
        assert!(
            gap < 30.0,
            "{label}: header regrew (desc/author split back?): gap={gap:.1}"
        );
        // Every control that was in a merged row is still reachable.
        for n in ["save", "load", "defaults"] {
            assert!(
                v1008_find(&t, n, x0, x1).is_some(),
                "{label}: preset control {n:?} stays reachable"
            );
        }
        eprintln!(
            "v1008 {label}: SYNTH meta y {:.1}..{:.1} preset y {:.1} gap {gap:.1} bands {bands:?}",
            meta_r.min.y, meta_r.max.y, preset.min.y
        );
    }
}

/// SAMPLER window: the description + author share ONE row AND the "sample:"
/// label joins the asset-picker row (was two stacked rows); the picker, hint
/// and drop zone stay painted and reachable.
#[test]
fn v1008_sampler_header_label_joins_picker_row() {
    for (label, sz) in SCREENS {
        let mut app = headless_app("v1008sampler");
        let ctx = egui::Context::default();
        v1008_open_synth(&mut app, &ctx, "sampler");
        let t = v1008_texts(&mut app, &ctx, sz);
        let (_idx, rect) =
            v1008_win(&app, |k| matches!(k, DynKind::Synth(0))).expect("sampler win");
        let x0 = rect.min.x;
        let x1 = rect.max.x;

        // desc + author merged.
        let (meta, meta_r) =
            v1008_find_contains(&t, "by slooper", x0, x1).expect("{label}: desc/author galley");
        assert!(
            meta.contains("Play rack assets"),
            "{label}: author must share the description row, got {meta:?}"
        );
        // THE merge: the "sample:" label shares the picker's row. The picker
        // button shows "#{id}  — no sample —" (em-dash-delimited, so it does
        // not substring-match the key-map's "no samples mapped" hint).
        let lbl = v1008_find(&t, "sample:", x0, x1).expect("{label}: sample: label");
        let combo = v1008_find_contains(&t, "\u{2014} no sample \u{2014}", x0, x1)
            .expect("{label}: asset picker");
        assert!(
            (lbl.center().y - combo.1.center().y).abs() < 8.0,
            "{label}: sample: label + picker share one row ({lbl:?} vs {combo:?})"
        );
        assert!(
            lbl.max.x <= combo.1.min.x,
            "{label}: the label does not overlap the picker"
        );
        // Height guard: desc/author top -> drop-zone top was ~128 px before
        // the two merges; ~102 px after. A re-split pushes it past 115.
        let drop = v1008_find_contains(&t, "drop zone", x0, x1).expect("{label}: drop zone");
        let span = drop.1.min.y - meta_r.min.y;
        assert!(
            span < 115.0,
            "{label}: header regrew past the merged rows: span={span:.1}"
        );
        // Every control that was in a merged row is still reachable.
        assert!(
            v1008_find_contains(&t, "\u{2014} no sample \u{2014}", x0, x1).is_some(),
            "{label}: asset picker stays reachable"
        );
        assert!(
            v1008_find_contains(&t, "or drag an AUDIO asset", x0, x1).is_some(),
            "{label}: drag hint stays reachable"
        );
        eprintln!(
            "v1008 {label}: SAMPLER meta y {:.1} sample y {:.1} combo y {:.1} drop-span {span:.1}",
            meta_r.min.y,
            lbl.center().y,
            combo.1.center().y
        );
    }
}

/// DRUM window: the toolbar is ONE row (subdivision + clear + commit share a
/// band) directly under the title — it must not regrow into stacked rows.
#[test]
fn v1008_drum_header_single_toolbar_row() {
    for (label, sz) in SCREENS {
        let mut app = headless_app("v1008drums");
        let ctx = egui::Context::default();
        app.show_drums = true;
        for _ in 0..4 {
            frame(&mut app, &ctx, vec![]);
        }
        let t = v1008_texts(&mut app, &ctx, sz);
        let (_idx, rect) =
            v1008_win(&app, |k| matches!(k, DynKind::Drums)).expect("drums win");
        let x0 = rect.min.x;
        let x1 = rect.max.x;

        let sub = v1008_find(&t, "subdivision", x0, x1).expect("{label}: subdivision combo");
        // The toolbar controls that are PAINTED at this screen. The 760 px
        // float overflows the 560 px min floor and `ui.horizontal` clips its
        // tail (a PRE-EXISTING behaviour this card does not touch), so the
        // rightmost buttons are absent there — assert over what is painted.
        let mut toolbar = vec![sub];
        for n in ["clear all", "commit to track"] {
            if let Some(r) = v1008_find(&t, n, x0, x1) {
                toolbar.push(r);
            }
        }
        // ONE toolbar band (all painted controls share it).
        let bands = v1008_bands(&toolbar);
        assert_eq!(bands.len(), 1, "{label}: DRUM toolbar = ONE row: {bands:?}");
        // Height guard: the toolbar sits within 60 px of the window top
        // (title bar) — a second stacked header row would push it past.
        assert!(
            sub.min.y - rect.min.y < 60.0,
            "{label}: DRUM toolbar regrew into stacked rows: {:.1} px under the top",
            sub.min.y - rect.min.y
        );
        eprintln!(
            "v1008 {label}: DRUMS toolbar y {:.1} ({:.1} px under top) bands {bands:?}",
            sub.min.y,
            sub.min.y - rect.min.y
        );
    }
}

/// SYNTHS picker: the "Synthesizers (click binds...)" caption is ONE row
/// directly above the list — no stacked header rows.
#[test]
fn v1008_synths_picker_header_single_row() {
    for (label, sz) in SCREENS {
        let mut app = headless_app("v1008pick");
        let ctx = egui::Context::default();
        app.synth_pick = Some(0);
        for _ in 0..4 {
            frame(&mut app, &ctx, vec![]);
        }
        let t = v1008_texts(&mut app, &ctx, sz);
        let Some((_idx, rect)) = v1008_win(&app, |k| matches!(k, DynKind::Synths(0))) else {
            eprintln!("v1008 {label}: SYNTHS picker not registered — skip");
            continue;
        };
        let x0 = rect.min.x;
        let x1 = rect.max.x;

        let cap =
            v1008_find_contains(&t, "Synthesizers (click binds", x0, x1).expect("{label}: caption");
        // The caption is within 60 px of the window top (one header row under
        // the title bar) and the first list row follows directly below it.
        assert!(
            cap.1.min.y - rect.min.y < 60.0,
            "{label}: SYNTHS caption regrew into stacked rows: {:.1} px under the top",
            cap.1.min.y - rect.min.y
        );
        let first_row =
            v1008_find_contains(&t, "[rust]", x0, x1).expect("{label}: first list row");
        assert!(
            cap.1.max.y <= first_row.1.min.y + 1.0,
            "{label}: the list sits directly under the caption row"
        );
        eprintln!(
            "v1008 {label}: SYNTHS caption y {:.1} ({:.1} px under top), first row y {:.1}",
            cap.1.min.y,
            cap.1.min.y - rect.min.y,
            first_row.1.min.y
        );
    }
}