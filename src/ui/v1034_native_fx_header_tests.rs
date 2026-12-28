//! v1034 (card t_11da752f, UI sweep native-fx-header): the bundled-effect
//! window's stacked header bands. Family idiom v594/v1008/v1011 (stacked
//! separators retire with the rows they bracketed; NEVER touch the
//! float/dock/x chips or a control's reachability). Doctrine laws 6 (the
//! shared strip/param_row renderers), 7 (no new tokens), 10 (this pin).
//!
//! Measured BEFORE (Chorus Doubler, track 1, default 1440x853; the float keeps
//! its rect so the 853-fold and 560x380-min bands are identical):
//!   title bar (y 23..44) / user-preset strip / SEPARATOR / description
//!   caption / SECOND SEPARATOR / first slider row  -> first row label at
//!   y=130.5, 86.5 px under the title bar; header = 2 separators.
//! AFTER: the redundant second separator is retired (the weak caption reads
//! as the header's last line) -> first row label 121.5, 77.5 px under the
//! title bar; header = strip + ONE separator + caption. v1234 adds one
//! sidechain control band between the preset strip and that same separator.
//! The fixture retains the bundled Chorus descriptor and controls but hides
//! its newer visualizer export so this pin continues to measure the plain
//! auto editor.
//! (Merging the caption INTO the strip's wrapped row was measured and
//! REJECTED: the 2-line caption wraps to 3 in the narrower row, +9 px.)
use super::tests::{frame, headless_app, test_time};
use super::*;

/// One frame -> (text galleys + rects, horizontal separator-family lines).
fn v1034_shapes(
    app: &mut App,
    ctx: &egui::Context,
    screen: egui::Vec2,
) -> (Vec<(String, egui::Rect)>, Vec<egui::Rect>) {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, screen)),
        time: Some(test_time()),
        ..Default::default()
    };
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
    let texts = out
        .shapes
        .iter()
        .filter_map(|cs| match &cs.shape {
            egui::epaint::Shape::Text(t) => {
                let g = &t.galley.rect;
                Some((
                    t.galley.text().trim().to_string(),
                    egui::Rect::from_min_max(t.pos + g.min.to_vec2(), t.pos + g.max.to_vec2()),
                ))
            }
            _ => None,
        })
        .collect();
    let seps = out
        .shapes
        .iter()
        .filter_map(|cs| match &cs.shape {
            egui::epaint::Shape::LineSegment { points, .. }
                if points.len() == 2
                    && (points[0].y - points[1].y).abs() < 0.5
                    && (points[0].x - points[1].x).abs() >= 80.0 =>
            {
                Some(egui::Rect::from_two_pos(points[0], points[1]))
            }
            _ => None,
        })
        .collect();
    let prims = ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
    drop(prims);
    out.textures_delta.clear();
    (texts, seps)
}

/// The bundled-effect window header at the three layout points: exactly ONE
/// separator between the title bar and the first parameter row. Each header
/// row shares a band, the caption sits below the separator, and only the
/// v1234 sidechain row may add height to the consolidated header.
#[test]
fn v1034_native_fx_header_one_separator_one_caption_band() {
    for (label, sz) in [
        ("default", egui::vec2(1440.0, 853.0)),
        ("fold853", egui::vec2(853.0, 600.0)),
        ("min", egui::vec2(560.0, 380.0)),
    ] {
        let mut app = headless_app("v1034hdr");
        let ctx = egui::Context::default();
        // Keep the descriptor and its original two-line caption identical
        // while isolating the host header from the inline graph's geometry.
        // A NON-bundled stem is required: seed_api re-seeds embedded files
        // on every rescan, so a viz-hidden copy under a bundled stem would
        // be reverted before the scan reads it.
        let source = include_str!("../../effects/chorus.rs")
            .replace("fn slooper_effect_viz(", "fn fixture_hidden_visualizer(");
        let dir = app.fx_registry.dir().to_path_buf();
        std::fs::write(dir.join("header_chorus.rs"), source).unwrap();
        app.rescan_fx();
        app.add_fx_script(0, "header_chorus");
        frame(&mut app, &ctx, vec![]);
        app.open_fx_editor(0, 0);
        // ONE settled frame feeds every assert (floating windows drift a few
        // px per extra headless frame - v66 trap).
        let mut r = v1034_shapes(&mut app, &ctx, sz);
        for _ in 0..4 {
            r = v1034_shapes(&mut app, &ctx, sz);
        }
        let (texts, seps) = r;
        let win = app
            .dyn_wins
            .iter()
            .position(|w| matches!(w.kind, DynKind::Fx(_, _)))
            .and_then(|i| app.dyn_rect(i + 4))
            .unwrap_or_else(|| panic!("{label}: fx editor window rect"));
        let (x0, x1) = (win[0], win[0] + win[2]);
        let find = |needle: &str, exact: bool| -> egui::Rect {
            texts
                .iter()
                .rev()
                .find(|(s, rc)| {
                    (if exact { s == needle } else { s.contains(needle) })
                        && rc.center().x >= x0
                        && rc.center().x <= x1
                })
                .map(|(_, rc)| *rc)
                .unwrap_or_else(|| panic!("{label}: {needle:?} not painted in the fx window"))
        };
        let title = find("Chorus Doubler \u{2014} track 1", true);
        let preset = find("user preset", true);
        let save = find("Save", true);
        let delete = find("Delete", true);
        // The fixture's stem is NOT in the registry's bundled-stereo key
        // exemption (fx.rs load_effect), so the instance takes the ABI
        // default — it exports process hooks, so the host reads it as
        // "owns its key" — and the sidechain row paints its chips-only
        // variant: the "Sidechain" chip + the source chip, no toggle or
        // Amount. The band geometry is identical across variants; the
        // full-variant controls are pinned by v1234's own pins.
        let sc_chip = find("Sidechain", true);
        let source = find("no source, pick in mixer SC", true);
        let caption = find("Modulated-delay chorus", false);
        let first = find("rate", true);

        // Every strip control stays painted + shares ONE band.
        for (n, rc) in [("save", save), ("delete", delete)] {
            assert!(
                (rc.center().y - preset.center().y).abs() < 8.0,
                "{label}: {n} shares the preset strip band ({rc:?} vs {preset:?})"
            );
        }
        // Bands stack preset strip -> sidechain -> caption -> first row.
        let strip_bot = preset.max.y.max(save.max.y).max(delete.max.y);
        assert!(
            (source.center().y - sc_chip.center().y).abs() < 8.0,
            "{label}: source shares the sidechain band ({source:?} vs {sc_chip:?})"
        );
        let sc_top = sc_chip.min.y.min(source.min.y);
        let sc_bot = sc_chip.max.y.max(source.max.y);
        assert!(sc_top >= strip_bot - 1.0 && caption.min.y >= sc_bot - 1.0,
            "{label}: preset, sidechain and caption bands must not overlap");
        assert!(
            first.min.y >= caption.max.y - 1.0,
            "{label}: first param row sits under the caption ({first:?} vs {caption:?})"
        );
        // Keep just the original separator after the top controls; no new
        // separator around the sidechain row or below the caption.
        let hdr: Vec<&egui::Rect> = seps
            .iter()
            .filter(|s| {
                s.min.x >= x0
                    && s.max.x <= x1 + 2.0
                    && s.center().y > title.max.y
                    && s.center().y < first.min.y
            })
            .collect();
        assert_eq!(
            hdr.len(),
            1,
            "{label}: header = preset + sidechain + ONE separator + caption, got {hdr:?}"
        );
        assert!(
            hdr[0].center().y >= sc_bot - 2.0 && hdr[0].center().y <= caption.min.y + 2.0,
            "{label}: the one separator sits between the sidechain and caption ({:?})",
            hdr[0]
        );
        // Keep the original 82 px budget, plus one standard control band.
        let h = first.min.y - title.max.y;
        assert!(
            h < 82.0 + crate::kit::TB_BTN_H,
            "{label}: header regrew (second separator back?): {h:.1} px"
        );
        eprintln!("v1034 {label}: header {h:.1} px, seps {}", hdr.len());
    }
}
