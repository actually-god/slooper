//! v3450 (card t_75971089): body, button and small text are one point larger
//! than egui's defaults. Measured on the frames the app paints, at 1x scale.
use super::tests::{frame, headless_app, test_time};
use super::*;
use crate::kit::{TEXT_BODY_PX, TEXT_SMALL_PX};
use egui::TextStyle;

struct Text {
    text: String,
    px: f32,
    rect: egui::Rect,
    clip: egui::Rect,
}

fn texts(app: &mut App, ctx: &egui::Context) -> Vec<Text> {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
        time: Some(test_time()),
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
    out.textures_delta.clear();
    out.shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Text(t) => Some(Text {
                text: t.galley.text().to_string(),
                px: t.galley.job.sections.first()?.format.font_id.size,
                rect: t.visual_bounding_rect(),
                clip: s.clip_rect,
            }),
            _ => None,
        })
        .collect()
}

fn open(tag: &str) -> (App, egui::Context) {
    let mut app = headless_app(tag);
    (app.show_rack, app.show_mixer) = (true, true);
    let ctx = egui::Context::default();
    frame(&mut app, &ctx, vec![]);
    (app, ctx)
}

/// Both looks start from the larger sizes, a theme's `text.scale` multiplies
/// them once, and leaving the theme brings them back.
#[test]
fn v3450_default_text_is_one_point_larger() {
    let egui_sizes = egui::style::default_text_styles();
    let (mut app, ctx) = open("v3450-sizes");
    for (theme, light, scale) in
        [("", false, 1.0), ("", true, 1.0), ("minimal", false, 1.05), ("minimal", true, 1.05), ("", false, 1.0)]
    {
        (app.ui_theme, app.light_theme) = (theme.into(), light);
        for _ in 0..2 {
            frame(&mut app, &ctx, vec![]);
        }
        let style = ctx.global_style();
        for (text, font) in &egui_sizes {
            let larger = [TextStyle::Small, TextStyle::Body, TextStyle::Button].contains(text);
            let want = (font.size + if larger { 1.0 } else { 0.0 }) * scale;
            let got = &style.text_styles[text];
            assert!((got.size - want).abs() < 0.01, "{theme:?} light={light} {text:?}: {got:?}, want {want}");
            assert_eq!(got.family, font.family, "{text:?}");
        }
        assert_eq!((app.gui_scale, ctx.zoom_factor()), (1.0, 1.0), "the interface scale stays");
    }
}

#[test]
fn v3450_custom_typography_survives_first_frame() {
    let mut app = headless_app("v3450-custom");
    let ctx = egui::Context::default();
    let custom = egui::FontId::monospace(16.0);
    ctx.all_styles_mut(|s| {
        s.text_styles.insert(TextStyle::Body, custom.clone());
    });
    frame(&mut app, &ctx, vec![]);
    let style = ctx.global_style();
    assert_eq!(style.text_styles[&TextStyle::Body], custom);
    assert_eq!(style.text_styles[&TextStyle::Button].size, TEXT_BODY_PX);
}

/// The toolbar, rack and mixer paint the larger text whole. Their panels keep
/// their size, and text with a size of its own keeps that.
#[test]
fn v3450_toolbar_rack_and_mixer_fit_the_larger_text() {
    let (mut app, ctx) = open("v3450-fit");
    for _ in 0..4 {
        frame(&mut app, &ctx, vec![]);
    }
    assert!((app.dock_rects[0][2] - 323.0).abs() < 1.0, "rack width: {:?}", app.dock_rects[0]);
    let strip = app.mix_strip_rects[0].1;
    assert!((strip.height() - TRACK_AUTO_H).abs() < 0.5, "mixer strip height: {strip:?}");

    let seen = texts(&mut app, &ctx);
    let find = |area: egui::Rect, name: &str| {
        let hit = seen.iter().find(|t| t.text.trim() == name && area.contains(t.rect.center()));
        let t = hit.unwrap_or_else(|| panic!("{name:?} is not painted in {area:?}"));
        assert!(t.clip.expand(0.5).contains_rect(t.rect), "{name:?} is cut off: {:?} in {:?}", t.rect, t.clip);
        t
    };
    let top = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1440.0, 44.0));
    let rack = egui::Rect::from_min_max(egui::pos2(0.0, 44.0), egui::pos2(340.0, 853.0));
    for (area, px, names) in [
        (top, TEXT_BODY_PX, &["PLAY", "bpm", "beat", "Save", "Save as", "Load", "Windows", "Export"][..]),
        (top, TEXT_SMALL_PX, &["FOLLOW", "LOOP REC", "COUNT-IN", "METRO", "+ time"]),
        (top, 18.0, &["slooper \u{b7} untitled"]),
        (top, 13.0, &["120", "4"]),
        (rack, TEXT_BODY_PX, &["ASSET RACK", "+ folder", "collapse all", "expand all", "group: type", "scan", "+ sub"]),
        (rack, TEXT_SMALL_PX, &["automation", "project", "kick"]),
        (rack, 9.0, &["AUDIO"]),
        (strip, TEXT_SMALL_PX, &["vol", "gain", "pan", "dB", "FX", "\u{266a} piano", "Route", "SC", "0c/1L"]),
    ] {
        for name in names {
            assert_eq!(find(area, name).px, px, "{name:?}");
        }
    }
    // The strip's fixed 15 px rows hold 13 px names; they must not get smaller.
    for name in ["Track 1", "REC", "on", "solo"] {
        assert!(find(strip, name).px >= 13.0, "{name:?}");
    }
    let row = ["+ folder", "collapse all", "expand all", "group: type"].map(|n| find(rack, n).rect);
    for w in row.windows(2) {
        assert!(
            w[0].right() < w[1].left() && (w[0].center().y - w[1].center().y).abs() < 3.0,
            "one rack toolbar row: {row:?}"
        );
    }
}
