//! v1066 (card t_82fc8c0e, UI sweep native-fx-align): pins for the native
//! effect windows. Laws 6/7/10: ONE shared param-row renderer, one kit token
//! (`kit::FX_VALUE_BOX_W`), pins drive the real window through `ui_root`.
//!   (a) stock rows: every row's rail, value box AND caption share one left
//!       edge (<= 1 px) in every bundled auto window, at 1440 and 853 px wide;
//!   (b) script GUIs: a caption / checkbox shares the vertical centre of the
//!       controls it labels (<= 1 px): space_echo `presets:`, parametric_eq
//!       `B1: ...` band label, waveshaper `dc-removal` vs its knob row.
use super::tests::{frame, fresh_ctx, headless_app, test_time};
use super::*;

type Texts = Vec<(String, f64, f64, f64, f64)>;
type Rects = Vec<(egui::Color32, egui::Rect)>;

/// One settled frame -> (text galleys as (text, x0, y0, x1, y1), filled rects).
fn shot(app: &mut App, ctx: &egui::Context, sz: egui::Vec2) -> (Texts, Rects) {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, sz)),
        time: Some(test_time()),
        ..Default::default()
    };
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
    let mut texts = Vec::new();
    let mut rects = Vec::new();
    let start = out
        .shapes
        .iter()
        .position(|cs| matches!(&cs.shape, egui::epaint::Shape::Text(t) if t.galley.text().contains("track 1") && t.galley.text().contains('\u{2014}')))
        .unwrap_or(0);
    for cs in out.shapes.iter().skip(start) {
        match &cs.shape {
            egui::epaint::Shape::Text(t) => {
                let g = &t.galley.rect;
                texts.push((
                    t.galley.text().trim().to_string(),
                    (t.pos.x + g.min.x) as f64,
                    (t.pos.y + g.min.y) as f64,
                    (t.pos.x + g.max.x) as f64,
                    (t.pos.y + g.max.y) as f64,
                ));
            }
            egui::epaint::Shape::Rect(cr) => rects.push((cr.fill, cr.rect)),
            _ => {}
        }
    }
    let prims = ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
    drop(prims);
    out.textures_delta.clear();
    (texts, rects)
}

fn settle(app: &mut App, ctx: &egui::Context, sz: egui::Vec2) -> (Texts, Rects) {
    let mut t = shot(app, ctx, sz);
    for _ in 0..3 {
        t = shot(app, ctx, sz);
    }
    t
}

/// One app with every script of `fxs` in its effects folder.
fn fx_app(tag: &str, fxs: &[(String, String)]) -> App {
    let mut app = headless_app(tag);
    for (stem, src) in fxs {
        std::fs::write(app.fx_registry.dir().join(format!("{stem}.rs")), src).unwrap();
    }
    app.rescan_fx();
    app
}

/// Open `stem`'s window as the only effect, in a new context.
fn open(app: &mut App, stem: &str) -> egui::Context {
    app.fx_editors.clear();
    app.fx_rows[0].clear();
    let ctx = fresh_ctx(app);
    app.add_fx_script(0, stem);
    frame(app, &ctx, vec![]);
    app.open_fx_editor(0, 0);
    assert!(!app.fx_editors.is_empty(), "{stem}: its window opens");
    frame(app, &ctx, vec![]); // opens at 1440 wide; `settle` then sizes the screen
    ctx
}

/// Every bundled effect script (stem, source), sorted.
fn bundled() -> Vec<(String, String)> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("effects");
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "rs"))
        .filter_map(|p| p.file_stem().map(|s| s.to_string_lossy().to_string()))
        .filter(|s| s != "effect_api" && s != "template")
        .collect();
    names.sort();
    names
        .into_iter()
        .map(|n| {
            let src = std::fs::read_to_string(dir.join(format!("{n}.rs"))).unwrap();
            (n, src)
        })
        .collect()
}

/// Stock-row columns, one entry per row: (rail x, value-box x, caption x).
fn stock_cols(app: &mut App, stem: &str, sz: egui::Vec2) -> Option<(Vec<f64>, Vec<f64>, Vec<f64>)> {
    let ctx = open(app, stem);
    let (texts, rects) = settle(app, &ctx, sz);
    let cap = texts.iter().find(|(t, ..)| t == "user preset")?;
    let strip_cy = (cap.2 + cap.4) / 2.0;
    let gray = ctx.global_style().visuals.widgets.inactive.weak_bg_fill;
    let ext = ctx.global_style().visuals.extreme_bg_color;
    let is_box = |f: &egui::Color32| *f == gray || *f == ext;
    let rails: Vec<&egui::Rect> = rects
        .iter()
        .filter(|(f, r)| is_box(f) && r.height() > 6.0 && r.height() < 10.0 && r.width() > 60.0 && r.width() < 130.0 && r.min.y as f64 > strip_cy)
        .map(|(_, r)| r)
        .collect();
    let boxes: Vec<&egui::Rect> = rects
        .iter()
        .filter(|(f, r)| is_box(f) && r.height() > 15.0 && r.height() < 21.0 && r.width() > 25.0 && r.width() < 70.0 && r.min.y as f64 > strip_cy)
        .map(|(_, r)| r)
        .collect();
    if rails.is_empty() || boxes.len() < rails.len() {
        return None;
    }
    let (mut rail_x, mut box_x, mut cap_x) = (Vec::new(), Vec::new(), Vec::new());
    for rl in &rails {
        rail_x.push(rl.min.x as f64);
        let cy = rl.center().y as f64;
        let Some(b) = boxes.iter().find(|b| (b.center().y as f64 - cy).abs() < 1.5) else { continue };
        box_x.push(b.min.x as f64);
        if let Some((_, x0, ..)) = texts
            .iter()
            .filter(|(t, x0, y0, _, y1)| !t.is_empty() && ((*y0 + *y1) / 2.0 - cy).abs() < 3.0 && *x0 > b.max.x as f64 + 1.0 && *x0 < b.max.x as f64 + 40.0)
            .min_by(|a, b| a.1.partial_cmp(&b.1).unwrap())
        {
            cap_x.push(*x0);
        }
    }
    Some((rail_x, box_x, cap_x))
}

fn spread(v: &[f64]) -> f64 {
    v.iter().cloned().fold(f64::MIN, f64::max) - v.iter().cloned().fold(f64::MAX, f64::min)
}

#[test]
fn v1066_native_fx_stock_rows_share_one_column() {
    let mut checked = 0;
    let fxs = bundled();
    let mut app = fx_app("v1066p", &fxs);
    // default (1440), the 853 px window, and the FX body floor (412 = FX_BODY_MIN_W).
    for sz in [egui::vec2(1440.0, 853.0), egui::vec2(853.0, 853.0), egui::vec2(412.0, 853.0)] {
        for (stem, _) in &fxs {
            let Some((rail_x, box_x, cap_x)) = stock_cols(&mut app, stem, sz) else { continue };
            if rail_x.len() < 2 {
                continue;
            }
            checked += 1;
            // No overlap along the row: rail (100 px) < value box (48 px) < caption.
            let rail_r = rail_x[0] + 100.0;
            assert!(rail_r <= box_x[0] + 0.5, "{stem}@{}: rail ends {rail_r} before the value box {:?}", sz.x, box_x[0]);
            assert!(box_x[0] + f64::from(crate::kit::FX_VALUE_BOX_W) <= cap_x[0] + 0.5, "{stem}@{}: value box clear of its caption (box {:?}, caption {:?})", sz.x, box_x[0], cap_x[0]);
            eprintln!("DIAG {stem}@{}: rail_x={:.1} box_x={:.1} cap_x={:.1} rows={} spreads rail/box/cap = {:.2}/{:.2}/{:.2}", sz.x, rail_x[0], box_x[0], cap_x[0], rail_x.len(), spread(&rail_x), spread(&box_x), spread(&cap_x));
            assert!(spread(&rail_x) <= 1.0, "{stem}@{}: rails one column: {rail_x:?}", sz.x);
            assert!(spread(&box_x) <= 1.0, "{stem}@{}: value boxes one column: {box_x:?}", sz.x);
            assert_eq!(cap_x.len(), rail_x.len(), "{stem}@{}: every row has a caption: {cap_x:?}", sz.x);
            assert!(spread(&cap_x) <= 1.0, "{stem}@{}: captions share one left edge: {cap_x:?}", sz.x);
        }
    }
    assert!(checked >= 20, "pin must exercise the stock windows ({checked})");
}

fn cy_of(texts: &Texts, needle: &str) -> f64 {
    let t = texts.iter().find(|(t, ..)| t.contains(needle)).unwrap_or_else(|| panic!("galley {needle:?} missing"));
    (t.2 + t.4) / 2.0
}

fn btn_cy(rects: &Rects, near_cy: f64, min_x: f32, max_x: f32) -> f64 {
    let h = crate::kit::TB_BTN_H;
    rects
        .iter()
        .filter(|(_, r)| (r.height() - h).abs() < 0.6 && r.min.x >= min_x && r.max.x <= max_x && (r.center().y as f64 - near_cy).abs() < 8.0)
        .map(|(_, r)| r.center().y as f64)
        .next()
        .unwrap_or_else(|| panic!("no {h}px control near cy {near_cy}"))
}

#[test]
fn v1066_native_fx_script_captions_centre_on_their_controls() {
    let sz = egui::vec2(1440.0, 853.0);
    let fxs = bundled();
    let mut app = fx_app("v1066c", &fxs);
    for (stem, _) in &fxs {
        let (cap, lo, hi) = match stem.as_str() {
            "space_echo" => ("presets:", 80.0f32, 900.0f32),
            "parametric_eq" => ("B1: ", 100.0, 700.0),
            "waveshaper" => ("dc-removal", 0.0, 0.0),
            _ => continue,
        };
        let ctx = open(&mut app, stem);
        let (texts, rects) = settle(&mut app, &ctx, sz);
        let c = cy_of(&texts, cap);
        if stem == "waveshaper" {
            // knob caption top = knob bottom + 8 = ky + 52; knob centre = ky + 22.
            let top = texts
                .iter()
                .filter(|(t, ..)| t.starts_with("drive ") || t.starts_with("mix ") || t.starts_with("out "))
                .map(|(_, _, y0, _, _)| *y0)
                .next()
                .expect("knob captions");
            let knob_centre = top - 30.0;
            eprintln!("DIAG waveshaper dc cy {c} knob centre {knob_centre}");
            assert!((c - knob_centre).abs() <= 1.0, "dc-removal centre {c} vs knob centre {knob_centre}");
        } else {
            let b = btn_cy(&rects, c, lo, hi);
            assert!((c - b).abs() <= 1.0, "{stem}: caption {cap:?} cy {c} vs its buttons cy {b}");
        }
    }
}

#[test]
fn v1066_native_fx_value_box_width_is_the_kit_token() {
    let src = include_str!("../fxgui.rs");
    let prod = &src[..src.find(concat!("\n#[cfg(test)]\n", "mod drop_order_tests")).unwrap_or(src.len())];
    assert_eq!(
        prod.matches(concat!("interact_size.x = crate::kit::", "FX_VALUE_BOX_W")).count(),
        1,
        "param_row sets the value-box width from the kit token, once"
    );
    let kit = include_str!("../kit.rs");
    assert_eq!(kit.matches(concat!("pub(crate) const FX_VALUE_", "BOX_W: f32 = 48.0;")).count(), 1);
}
