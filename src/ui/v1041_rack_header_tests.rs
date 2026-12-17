//! v1041 (card t_0bc54562): ASSET RACK body-header consolidation. The rack
//! body used to stack THREE header rows: the "+ folder" button row, the
//! collapse/expand/group row, and (when empty) the hint label. Now the four
//! toolbar buttons SHARE one horizontal_wrapped row (v1027 idiom; wrapping
//! instead of clipping at narrow widths, v30/v32 law) and the empty-rack
//! hint trails the toolbar as a weak footnote (v1031 idiom). dyn_window
//! title chrome untouched. Pins drive the real rack through frame()/ui_root
//! and read painted galleys (baseline at default size, before -> after:
//! control rows 2 -> 1; toolbar-to-"project assets" band 52.5 px -> 31.5 px).
use super::tests::{frame, headless_app, test_time};
use super::*;

/// (text, rect) of every painted galley, one 1440x853 pass.
fn rects(app: &mut App, ctx: &egui::Context) -> Vec<(String, egui::Rect)> {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1440.0, 853.0),
        )),
        time: Some(test_time()),
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
    let v = out
        .shapes
        .iter()
        .filter_map(|cs| match &cs.shape {
            egui::epaint::Shape::Text(t) => Some((
                t.galley.text().to_string(),
                t.galley.rect.translate(t.pos.to_vec2()),
            )),
            _ => None,
        })
        .collect();
    let prims = ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
    drop(prims);
    out.textures_delta.clear();
    v
}

fn find(all: &[(String, egui::Rect)], t: &str) -> egui::Rect {
    all.iter()
        .find(|(k, _)| k.contains(t))
        .unwrap_or_else(|| {
            panic!(
                "'{t}' not painted: {:?}",
                all.iter().map(|(k, _)| k).collect::<Vec<_>>()
            )
        })
        .1
}

/// press+release in separate frames (the tests-mod click_pt, inlined: it is
/// private to that module).
fn click(app: &mut App, ctx: &egui::Context, p: egui::Pos2) {
    let ev = |pressed: bool| egui::Event::PointerButton {
        pos: p,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    frame(app, ctx, vec![egui::Event::PointerMoved(p), ev(true)]);
    frame(app, ctx, vec![ev(false)]);
}

/// Geometry pin: all four toolbar buttons share ONE row at default size —
/// same galley band, left-to-right, no overlap — and the header band shrank
/// (toolbar top -> "project assets" header < 40 px; pre-v1041 = 52.5 px).
/// The group toggle stays reachable through a real click on the row.
#[test]
fn v1041_rack_toolbar_single_row() {
    let mut app = headless_app("v1041row");
    let ctx = egui::Context::default();
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![]);
    let all = rects(&mut app, &ctx);
    let f = find(&all, "+ folder");
    let c = find(&all, "collapse all");
    let e = find(&all, "expand all");
    let g = find(&all, "group: type");
    // ONE row: identical galley band for all four controls.
    assert_eq!(
        (f.min.y, f.max.y),
        (c.min.y, c.max.y),
        "'+ folder' and 'collapse all' must share one row band"
    );
    assert_eq!((f.min.y, f.max.y), (e.min.y, e.max.y), "row band: expand all");
    assert_eq!((f.min.y, f.max.y), (g.min.y, g.max.y), "row band: group");
    // Left-to-right order with gaps: no two controls overlap.
    assert!(
        f.max.x < c.min.x && c.max.x < e.min.x && e.max.x < g.min.x,
        "toolbar controls must not overlap: {:?} {:?} {:?} {:?}",
        f,
        c,
        e,
        g
    );
    // Consolidated geometry: the band from the toolbar to the pinned-
    // assets header is ONE row + spacing, never the old two-row stack.
    let proj = find(&all, "project assets");
    assert!(
        proj.min.y - f.min.y < 40.0,
        "header band regrew (two rows?): toolbar y={} -> project assets y={}",
        f.min.y,
        proj.min.y
    );
    // Reachability: the group toggle flips through a real click on the
    // consolidated row (the v29 behaviour pins cover collapse/expand).
    let before = app.rack_group_by_dir;
    click(&mut app, &ctx, g.center());
    assert_ne!(
        app.rack_group_by_dir, before,
        "group toggle must stay reachable in the consolidated row"
    );
}

/// The empty-rack hint is a FOOTNOTE below the toolbar, not a stacked
/// header row: painted once, under the button band, above the project-
/// assets section — and absent whenever the rack has a folder.
#[test]
fn v1041_rack_empty_hint_is_footnote() {
    let mut app = headless_app("v1041hint");
    let ctx = egui::Context::default();
    // Non-empty (default headless rack): no hint anywhere.
    frame(&mut app, &ctx, vec![]);
    let all = rects(&mut app, &ctx);
    assert!(
        !all.iter().any(|(k, _)| k.contains("Add a folder:")),
        "the hint is an EMPTY-rack state, not standing chrome"
    );
    // Empty rack: hint paints once, BELOW the toolbar band.
    app.rack.clear();
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![]);
    let all = rects(&mut app, &ctx);
    let hints: Vec<_> = all
        .iter()
        .filter(|(k, _)| k.contains("Add a folder:"))
        .collect();
    assert_eq!(hints.len(), 1, "hint paints exactly once");
    let toolbar = find(&all, "+ folder");
    let hint = hints[0].1;
    let proj = find(&all, "project assets");
    assert!(
        hint.min.y >= toolbar.max.y,
        "hint must sit below the toolbar (hint y={} vs toolbar bottom {})",
        hint.min.y,
        toolbar.max.y
    );
    assert!(
        proj.min.y > hint.max.y,
        "the pinned-assets section follows the footnote"
    );
}