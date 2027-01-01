//! v1065 (card t_747a4ba4, UI sweep native-fx-style): the bundled-effect
//! window's controls wear the main GUI's shared style tokens. Laws 6/7/8/10.
//!
//! DRIFT FOUND (before -> after, measured on the painted chorus frame at the
//! default 1440x853; reference named per widget):
//!   * preset-name box: typed text painted 9 px (`TextStyle::Small` font on a
//!     bare `TextEdit`) next to its own hint, while the hosted PARAMETERS
//!     preset bar and every dialog box paint body size
//!     -> `kit::dialog_field` (ref: SAVE PROJECT / PARAMETERS name box).
//!   * `Delete`: plain-tone label, but presetbar's in-picker delete wears the
//!     kit DESTROY identity (v181 TS-025 R6) -> `kit::chip(..).color(destroy)`
//!     (4.31:1 on the 60-gray button fill, law 8 >= 3:1; hover fill 3.69:1).
//!   * caption / description / status echo: spelled `.weak().small()` recipes
//!     -> `kit::dialog_note` (same px, same tone: zero visual change).
//!   * `Save`/`Delete`/script `button`: `.small()` recipes -> `kit::chip`
//!     (ref: the mixer chips); script button / checkbox bands read
//!     `kit::TB_BTN_H` (20 px, the top bar's toggle height) - was a literal 20.
//!   * param-row + script sliders: no trailing fill, while the clip-properties
//!     sliders (gain / fades) paint it -> `slider_trailing_fill` on, row height
//!     `kit::CLIP_SLIDER_H` (18 px; value box measured 18 px - zero layout move).
//!
//! Buttons / combo (body size default chrome, 2 px corners, 60-gray fill) already
//! matched the main GUI and are asserted so they stay that way.
use super::tests::{frame, headless_app, test_time};
use super::*;

type Paint = Vec<(String, f32, egui::Color32, egui::Rect)>;

fn settle(app: &mut App, ctx: &egui::Context, events: Vec<egui::Event>) -> (Paint, Vec<(egui::Color32, f32, egui::Rect)>) {
    let mut texts = Vec::new();
    let mut rects = Vec::new();
    for i in 0..4 {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
            time: Some(test_time()),
            events: if i == 0 { events.clone() } else { vec![] },
            ..Default::default()
        };
        ctx.global_style_mut(|s| s.animation_time = 0.0);
        let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
        texts.clear();
        rects.clear();
        for cs in out.shapes.iter() {
            match &cs.shape {
                egui::epaint::Shape::Text(t) => {
                    let g = &t.galley.rect;
                    let r = egui::Rect::from_min_max(t.pos + g.min.to_vec2(), t.pos + g.max.to_vec2());
                    if let Some(sec) = t.galley.job.sections.first() {
                        let f = &sec.format;
                        texts.push((t.galley.text().trim().to_string(), f.font_id.size, f.color, r));
                    }
                }
                egui::epaint::Shape::Rect(r) => rects.push((r.fill, r.corner_radius.nw as f32, r.rect)),
                _ => {}
            }
        }
        let prims = ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
        drop(prims);
        out.textures_delta.clear();
    }
    (texts, rects)
}

fn open(tag: &str, stem: &str, src: &str) -> (App, egui::Context) {
    let mut app = headless_app(tag);
    let ctx = egui::Context::default();
    let dir = app.fx_registry.dir().to_path_buf();
    std::fs::write(dir.join(format!("{stem}.rs")), src).unwrap();
    app.rescan_fx();
    app.add_fx_script(0, stem);
    frame(&mut app, &ctx, vec![]);
    app.open_fx_editor(0, 0);
    for _ in 0..5 {
        frame(&mut app, &ctx, vec![]);
    }
    (app, ctx)
}

fn find<'a>(p: &'a Paint, s: &str) -> &'a (String, f32, egui::Color32, egui::Rect) {
    p.iter()
        .rev()
        .find(|(t, ..)| t == s)
        .unwrap_or_else(|| panic!("galley {s:?} not painted"))
}

#[test]
fn v1065_native_fx_controls_wear_the_shared_style_tokens() {
    let (mut app, ctx) = open("v1065-chorus", "chorus", include_str!("../../effects/chorus.rs"));
    let pal = crate::kit::active_palette();
    let (t, rects) = settle(&mut app, &ctx, vec![]);

    // Notes: weak small, the dialog_note look (caption, description).
    let weak = ctx.global_style().visuals.weak_text_color();
    let cap = find(&t, "user preset");
    assert_eq!((cap.1, cap.2), (crate::kit::TEXT_SMALL_PX, weak.gamma_multiply(1.0)), "caption = dialog_note: {cap:?}");
    let desc = t.iter().find(|(s, ..)| s.starts_with("Modulated-delay chorus")).expect("description");
    assert_eq!((desc.1, desc.2), (crate::kit::TEXT_SMALL_PX, cap.2), "description = dialog_note: {desc:?}");

    // Buttons: kit::chip small; Delete wears DESTROY, Save the widget tone.
    let (save, del) = (find(&t, "Save"), find(&t, "Delete"));
    assert_eq!(save.1, crate::kit::TEXT_SMALL_PX, "Save is a chip");
    assert_eq!(del.1, crate::kit::TEXT_SMALL_PX, "Delete is a chip");
    assert_eq!(del.2, pal.destroy, "Delete wears the kit DESTROY identity (as presetbar's)");
    assert_ne!(save.2, pal.destroy, "Save keeps the plain widget tone");
    // Button chrome = the main GUI's 2 px / 60-gray fill, equal heights.
    let btn_fill = ctx.global_style().visuals.widgets.inactive.weak_bg_fill;
    for (n, b) in [("Save", save), ("Delete", del)] {
        let c = b.3.center();
        let chrome = rects
            .iter()
            .find(|(fill, rad, r)| *fill == btn_fill && *rad == 2.0 && r.contains(c))
            .unwrap_or_else(|| panic!("{n}: button chrome (theme fill, 2 px) not painted"));
        assert!((chrome.2.height() - 18.0).abs() < 0.6, "{n} chrome 18 px tall: {:?}", chrome.2);
    }

    // Name box: the hint is body size; TYPED text must be the same body size (was 9).
    let hint = find(&t, "new preset name").clone();
    assert_eq!(hint.1, crate::kit::TEXT_BODY_PX, "hint body size");
    let click = |app: &mut App, ctx: &egui::Context, p: egui::Pos2| {
        let ev = |pressed| egui::Event::PointerButton {
            pos: p,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        frame(app, ctx, vec![egui::Event::PointerMoved(p)]);
        frame(app, ctx, vec![ev(true)]);
        frame(app, ctx, vec![ev(false)]);
    };
    click(&mut app, &ctx, hint.3.center());
    frame(&mut app, &ctx, vec![egui::Event::Text("ab".into())]);
    let (t2, _) = settle(&mut app, &ctx, vec![]);
    let typed = find(&t2, "ab");
    assert_eq!(typed.1, crate::kit::TEXT_BODY_PX, "typed text paints at the hint's body size: {typed:?}");
    let boxr = rects
        .iter()
        .find(|(fill, _, r)| *fill == ctx.global_style().visuals.extreme_bg_color && r.contains(hint.3.center()))
        .map(|(.., r)| *r)
        .expect("name box fill");
    assert!((boxr.height() - 19.0).abs() < 0.6, "name box = dialog_field 19 px: {boxr:?}");

    // Sliders: trailing fill painted (selection tone) on EVERY param row's
    // rail, like the clip-properties sliders. 9 params at the default window,
    // of which `voices` is a dropdown (v2110).
    let sel = ctx.global_style().visuals.selection.bg_fill;
    let n_rows = 8;
    let rails = rects
        .iter()
        .filter(|(fill, _, r)| *fill == sel && r.width() > 1.0 && r.width() <= 100.5 && r.height() <= 9.0)
        .count();
    assert!(rails >= n_rows, "every param slider paints a trailing fill ({rails} < {n_rows})");
}

/// Completeness audit (source): the production half of fxgui.rs spells NONE of
/// the retired one-off recipes - everything rides the kit tokens. Needles are
/// concat-split so this file never self-matches (it is not fxgui.rs anyway).
#[test]
fn v1065_native_fx_source_rides_kit_tokens() {
    let src = include_str!("../fxgui.rs");
    let prod = &src[..src.find(concat!("\n#[cfg(test)]\n", "mod drop_order_tests")).unwrap_or(src.len())];
    let active: Vec<&str> = prod
        .lines()
        .filter(|l| {
            let t = l.trim_start();
            !t.starts_with("//")
        })
        .collect();
    let count = |needle: &str| active.iter().filter(|l| l.contains(needle)).count();
    for (needle, why) in [
        (concat!(".weak()", ".small()"), "spelled note recipe -> kit::dialog_note"),
        (concat!("TextEdit::", "singleline"), "bare text box -> kit::dialog_field"),
        (concat!("TextStyle::", "Small),"), "Small-font box -> kit::dialog_field"),
        (concat!("RichText::new(\"Sa", "ve\")"), "Save is kit::chip"),
        (concat!("RichText::new(\"Del", "ete\")"), "Delete is kit::chip + DESTROY"),
        (concat!("Vec2::new(w.max(24.0), ", "20.0)"), "button band = kit::TB_BTN_H"),
        (concat!("Vec2::new(320.0, ", "20.0)"), "checkbox band = kit::TB_BTN_H"),
    ] {
        assert_eq!(count(needle), 0, "retired recipe {needle:?} back in fxgui.rs: {why}");
    }
    for (needle, n) in [
        ("crate::kit::dialog_field(", 1),
        ("crate::kit::dialog_note(", 3),
        ("crate::kit::chip(", 7), // v1234: four more call sites in the shared sidechain row
        ("crate::kit::TB_BTN_H", 2),
        ("crate::kit::CLIP_SLIDER_H", 1),
        ("slider_trailing_fill = true", 2),
    ] {
        assert_eq!(
            active.iter().filter(|l| l.contains(needle)).count(),
            n,
            "{needle:?} call-site count"
        );
    }
}
