//! v1046 (card t_e3f1c6f5, UI sweep native-fx-scroll): the native effect
//! editor body (user-preset strip + auto rows / custom canvas) rides ONE
//! shared `kit::floating_scroll`. Pins drive the real floating window through
//! `ui_root` (the v1045 rig): at a roomy window nothing overflows (no bar);
//! at the forced minimum the published (content, viewport) extent shows
//! content past the viewport on the overflowing axis while the content
//! still COVERS the whole natural body (strip width + every row).
use super::tests::{frame, headless_app, test_time};
use super::*;

fn fx_idx(app: &App) -> usize {
    app.dyn_wins
        .iter()
        .position(|w| matches!(w.kind, DynKind::Fx(_, _)))
        .expect("fx editor window registered")
        + 4
}

fn rig(tag: &str, stem: &str, src: &str) -> (App, egui::Context, usize) {
    let mut app = headless_app(tag);
    let ctx = egui::Context::default();
    let dir = app.fx_registry.dir().to_path_buf();
    std::fs::write(dir.join(format!("{stem}.rs")), src).unwrap();
    app.rescan_fx();
    app.add_fx_script(0, stem);
    frame(&mut app, &ctx, vec![]);
    app.open_fx_editor(0, 0);
    // The dyn window registers on the first painted frame.
    for _ in 0..4 {
        frame(&mut app, &ctx, vec![]);
    }
    let idx = fx_idx(&app);
    (app, ctx, idx)
}

fn extent(app: &mut App, ctx: &egui::Context, win: [f32; 4]) -> (egui::Vec2, egui::Vec2) {
    let idx = fx_idx(app);
    *win_rect_mut(app, idx) = win;
    app.request_float_rect(idx, win);
    let sz = egui::vec2(1440.0, 853.0);
    for _ in 0..6 {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, sz)),
            time: Some(test_time()),
            ..Default::default()
        };
        ctx.global_style_mut(|s| s.animation_time = 0.0);
        let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
        let _ = ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
        out.textures_delta.clear();
    }
    ctx.data(|d| d.get_temp::<(egui::Vec2, egui::Vec2)>(egui::Id::new(crate::fxgui::FX_SCROLL_EXTENT)))
        .expect("fx scroll extent published")
}

/// Auto (chorus) and custom (autopan) flavours: roomy = fits (no bar);
/// minimum = the content covers the natural body and overflows the viewport.
#[test]
fn v1046_native_fx_body_scrolls_when_it_cannot_fit() {
    for (stem, src) in [
        ("chorus", include_str!("../../effects/chorus.rs")),
        ("autopan", include_str!("../../effects/autopan.rs")),
    ] {
        let (mut app, ctx, _) = rig(&format!("v1046-{stem}"), stem, src);
        let (c, v) = extent(&mut app, &ctx, [20.0, 20.0, 760.0, 800.0]);
        eprintln!("v1046 {stem} roomy: content {c:?} viewport {v:?}");
        assert!(
            c.x <= v.x + 1.0 && c.y <= v.y + 1.0,
            "{stem}: roomy window fits, no bar: {c:?} vs {v:?}"
        );
        let (c, v) = extent(&mut app, &ctx, [20.0, 20.0, 240.0, 140.0]);
        eprintln!("v1046 {stem} min: content {c:?} viewport {v:?}");
        assert!(c.x >= 300.0, "{stem}: content covers the preset strip row width: {c:?}");
        assert!(c.y >= 60.0, "{stem}: content covers strip + body: {c:?}");
        assert!(
            c.x > v.x + 1.0 || c.y > v.y + 1.0,
            "{stem}: the minimum window overflows (a bar paints): {c:?} vs {v:?}"
        );
        if stem == "chorus" {
            assert!(c.y >= 150.0, "chorus: all 9 param rows inside the content: {c:?}");
        }
    }
}

/// The DEFAULT-opened window shows NO bar: the opening size (strip floor
/// `FX_BODY_MIN_W` + body-height hint) covers the whole natural body for
/// both flavours, so the bars stay dormant until the user shrinks it.
#[test]
fn v1046_native_fx_default_window_shows_no_bar() {
    for (stem, src) in [
        ("chorus", include_str!("../../effects/chorus.rs")),
        ("autopan", include_str!("../../effects/autopan.rs")),
    ] {
        let (mut app, ctx, idx) = rig(&format!("v1046d-{stem}"), stem, src);
        let win = app.dyn_rect(idx).expect("fx window rect");
        let (c, v) = extent(&mut app, &ctx, win);
        eprintln!("v1046 {stem} default: win {win:?} content {c:?} viewport {v:?}");
        assert!(
            c.x <= v.x + 1.0 && c.y <= v.y + 1.0,
            "{stem}: default-open window fits its body, no bar: {c:?} vs {v:?}"
        );
    }
}
