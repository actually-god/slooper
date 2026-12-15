//! v513 (card t_44e4f08a, UI sweep main-style): the main GUI's shared
//! control-style tokens. Laws 6/7/8/10 of the UI doctrine.
use super::*;

/// Painted `(text, galley row height)` for every top-bar galley.
fn bar_rows(app: &mut App, ctx: &egui::Context) -> Vec<(String, f32)> {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 480.0))),
        time: Some(1.0 + ctx.cumulative_pass_nr() as f64 / 64.0),
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
    let mut rows = Vec::new();
    for cs in &out.shapes {
        if let egui::epaint::Shape::Text(t) = &cs.shape {
            rows.push((t.galley.text().to_string(), t.galley.rect.height()));
        }
    }
    let _ = ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
    out.textures_delta.clear();
    rows
}

/// The four lit-while-on top-bar toggles (METRO, LOOP REC, COUNT-IN, REC
/// GROUP) wear ONE label style: same galley height as METRO, the
/// reference (strong + small, via `kit::tb_toggle`).
#[test]
fn v513_topbar_toggles_share_one_label_style() {
    let mut app = headless_app("v513tog");
    let ctx = egui::Context::default();
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    bar_rows(&mut app, &ctx);
    let rows = bar_rows(&mut app, &ctx);
    let h = |n: &str| {
        rows.iter()
            .find(|(t, _)| t == n)
            .map(|(_, h)| *h)
            .unwrap_or_else(|| panic!("{n} not painted at 1440"))
    };
    let want = h("METRO");
    for n in ["METRO", "LOOP REC", "COUNT-IN", "REC GROUP"] {
        assert!((h(n) - want).abs() < 0.6, "{n}: row {} != token row {want}", h(n));
    }
}

/// Token values are frozen (zero visual drift vs the pre-sweep literals).
#[test]
fn v513_style_tokens_frozen() {
    assert_eq!(crate::kit::TB_BTN_H, 20.0);
    assert_eq!(crate::kit::TB_TOGGLE_W, 58.0);
    assert_eq!(crate::kit::TB_TOGGLE_WIDE_W, 84.0);
    assert_eq!(crate::kit::TB_PICK_W, 24.0);
    assert_eq!((crate::kit::CLIP_SLIDER_W, crate::kit::CLIP_SLIDER_H), (130.0, 16.0));
    assert_eq!(crate::kit::LANE_CAPTION_PX, 9.0);
}

/// Law 8: the warn tone the xruns / "automation target lost" labels now
/// wear (was bare YELLOW / ORANGE) clears 3:1 on the dark panel and, via
/// `legible`, on the light panel.
#[test]
fn v513_status_label_tone_clears_3to1() {
    let warn = crate::kit::active_palette().warn;
    for (name, v) in [("dark", egui::Visuals::dark()), ("light", crate::kit::light_visuals())] {
        let tone = crate::kit::legible(&v, warn);
        let r = crate::kit::contrast_ratio(tone, v.panel_fill);
        eprintln!("v513 {name}: warn on panel = {r:.2}:1");
        assert!(r >= 3.0, "{name}: {r:.2}:1 under the 3:1 floor");
    }
}

/// Completeness audit: the main-GUI surface (top bar helpers, grid toolbar,
/// clip-props strip, timeline lanes) carries none of the retired literals.
/// Needles are concat-split so this file never matches itself.
#[test]
fn v513_main_style_completeness_audit() {
    let src = include_str!("../ui.rs");
    let prod = &src[..src.find("\nmod tests").expect("mod tests anchor")];
    let active = |needle: &str| {
        prod.lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .any(|l| l.contains(needle))
    };
    for needle in [
        concat!("[58.0", ", 20.0]"),
        concat!("[22.0", ", 20.0]"),
        concat!("[24.0", ", 20.0]"),
        concat!("vec2(84.0", ", 0.0)"),
        concat!("[135.0", ", 16.0]"),
        concat!("[130.0", ", 16.0]"),
        concat!("Color32::", "ORANGE"),
    ] {
        assert!(!active(needle), "retired literal back in ui.rs: {needle}");
    }
    // The top-bar family still routes through the kit constructors.
    for needle in [
        concat!("crate::kit::tb_", "toggle("),
        concat!("crate::kit::TB_TOGGLE", "_W"),
        concat!("crate::kit::CLIP_SLIDER", "_W"),
        concat!("crate::kit::LANE_CAPTION", "_PX"),
    ] {
        assert!(active(needle), "kit token not wired: {needle}");
    }
}
