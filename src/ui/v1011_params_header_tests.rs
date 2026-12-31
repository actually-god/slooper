// v1011 (card t_22a51326, UI sweep hosted-header): the PARAMETERS window is
// the ONE hosted surface with stacked slooper header rows (filter row +
// description caption + separator above the list). The three bands merged
// into ONE horizontal_wrapped row (v594 SETTINGS idiom); the separator
// retired with them; the reclaimed band goes to the parameter list (the
// window-less plugin's GUI) via the scroll viewport cap (360 -> 370).
//
// Measured BEFORE (headless probe, 1440x853, floating window default
// 460x460 @ [420,140], V74Host fixture with 2 params):
//   filter row: TextEdit 183.5..202.5, "filter" label 190..205, count 188..198
//   description caption: 208..218 (x 427..795.8)
//   separator: LineSegment y=224, x 427..873 (content width)
//   list first widget ("preset name" box): 232.5
//   => 3 stacked slooper bands above the list + title chrome.
// Measured AFTER:
//   ONE wrapped row 181..215 (caption wraps to 2 text lines inside it)
//   list first widget: 222.5  => 10 px reclaimed, list top moved UP
//   no separator LineSegment anywhere in the header band.
// Laws 3 (config controls share the top row), 6 (same widgets, presetbar
// label column), 7 (no new colors: the caption keeps its .weak().small()
// RichText), 9 (no frozen const touched), 10 (this pin, same commit).

/// One painted frame -> (text galleys, separator-family shapes, per-galley
/// painted glyph meshes). Texts: trimmed galley string + absolute rect.
/// Separators: horizontal LineSegments >= 80 px wide — the family
/// `ui.separator()` paints in (the main window's track bands are Rects,
/// never caught here). Meshes: per NON-EMPTY galley, the trimmed text +
/// its per-row painted bounds (row-local bounds translated by galley pos
/// AND row offset — dropping the row offset lifts wrapped second lines a
/// whole line up). Overlap checks run on these meshes grouped by galley:
/// a floating window legitimately overlaps main-window content BEHIND it
/// (z-order), so only same-surface control pairs are comparable.
#[allow(clippy::type_complexity)]
fn v1011_frame_probe(
    app: &mut App,
    ctx: &egui::Context,
    screen: egui::Vec2,
) -> (
    Vec<(String, egui::Rect)>,
    Vec<egui::Rect>,
    Vec<(String, Vec<egui::Rect>)>,
) {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, screen)),
        time: Some(test_time()),
        ..Default::default()
    };
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
    let texts: Vec<(String, egui::Rect)> = out
        .shapes
        .iter()
        .filter_map(|cs| match &cs.shape {
            egui::epaint::Shape::Text(t) => {
                let g = t.galley.rect;
                let r =
                    egui::Rect::from_min_max(t.pos + g.min.to_vec2(), t.pos + g.max.to_vec2());
                Some((t.galley.text().trim().to_string(), r))
            }
            _ => None,
        })
        .collect();
    let seps: Vec<egui::Rect> = out
        .shapes
        .iter()
        .filter_map(|cs| match &cs.shape {
            egui::epaint::Shape::LineSegment { points, stroke } => {
                if points.len() == 2
                    && (points[0].y - points[1].y).abs() < 0.5
                    && (points[0].x - points[1].x).abs() >= 80.0
                    && stroke.width <= 10.0
                {
                    Some(egui::Rect::from_two_pos(points[0], points[1]))
                } else {
                    None
                }
            }
            _ => None,
        })
        .collect();
    let meshes: Vec<(String, Vec<egui::Rect>)> = out
        .shapes
        .iter()
        .filter_map(|cs| match &cs.shape {
            egui::epaint::Shape::Text(t) => {
                let text = t.galley.text().trim().to_string();
                if text.is_empty() {
                    return None;
                }
                let mut v = Vec::new();
                for pr in t.galley.rows.iter() {
                    let mb = pr.visuals.mesh_bounds;
                    if !mb.is_finite() {
                        continue;
                    }
                    let origin = t.pos + pr.pos.to_vec2();
                    v.push(egui::Rect::from_min_max(
                        origin + mb.min.to_vec2(),
                        origin + mb.max.to_vec2(),
                    ));
                }
                if v.is_empty() {
                    None
                } else {
                    Some((text, v))
                }
            }
            _ => None,
        })
        .collect();
    let prims = ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
    drop(prims);
    out.textures_delta.clear();
    (texts, seps, meshes)
}

/// Settle the window (4 frames) and return the LAST frame's probe. All
/// asserts read ONE frame — floating windows drift a few px per extra
/// headless frame (v66 trap), so cross-frame reads must never mix.
#[allow(clippy::type_complexity)]
fn v1011_settle(
    app: &mut App,
    ctx: &egui::Context,
    screen: egui::Vec2,
) -> (
    Vec<(String, egui::Rect)>,
    Vec<egui::Rect>,
    Vec<(String, Vec<egui::Rect>)>,
) {
    let mut t = v1011_frame_probe(app, ctx, screen);
    for _ in 0..3 {
        t = v1011_frame_probe(app, ctx, screen);
    }
    t
}

/// Last galley with exactly this text whose centre x lies in `x0..x1`.
fn v1011_find(t: &[(String, egui::Rect)], text: &str, x0: f32, x1: f32) -> Option<egui::Rect> {
    t.iter()
        .filter(|(s, r)| s == text && r.center().x >= x0 && r.center().x <= x1)
        .map(|(_, r)| *r)
        .next_back()
}

/// Last galley CONTAINING `needle` whose centre x lies in `x0..x1`.
fn v1011_find_contains(
    t: &[(String, egui::Rect)],
    needle: &str,
    x0: f32,
    x1: f32,
) -> Option<egui::Rect> {
    t.iter()
        .filter(|(s, r)| s.contains(needle) && r.center().x >= x0 && r.center().x <= x1)
        .map(|(_, r)| *r)
        .next_back()
}

/// The consolidated header: filter label + filter box + count + description
/// caption share ONE wrapped row; the separator between caption and list is
/// retired; the list sits 10 px higher than the 3-band layout. Asserted at
/// the default screen and the 560x380 minimum (window clamps, layout same).
#[test]
fn v1011_params_header_consolidated() {
    for (label, sz) in [
        ("default", egui::vec2(1440.0, 853.0)),
        ("min", egui::vec2(560.0, 380.0)),
    ] {
        let mut app = headless_app("v1011hdr");
        let ctx = egui::Context::default();
        let entry = v74_host_entry();
        v82_open_params(&mut app, &ctx, "v1011hdr", entry);
        let (texts, seps, meshes) = v1011_settle(&mut app, &ctx, sz);

        // Window band: the title galley centers on the window.
        let title = v1011_find(&texts, "v74host \u{2014} track 1 fx 1 \u{2014} parameters", 0.0, 2000.0)
            .unwrap_or_else(|| panic!("{label}: params window title not painted"));
        let wx0 = title.center().x - 230.0;
        let wx1 = title.center().x + 230.0;

        // Every header control still paints (AC: reachable, nothing lost).
        let filter = v1011_find(&texts, "filter", wx0, wx1)
            .unwrap_or_else(|| panic!("{label}: filter label"));
        let hint = v1011_find(&texts, "parameter name", wx0, wx1)
            .unwrap_or_else(|| panic!("{label}: filter box hint"));
        let count = v1011_find(&texts, "2 params", wx0, wx1)
            .unwrap_or_else(|| panic!("{label}: count label"));
        let caption = v1011_find_contains(&texts, "no window of its own", wx0, wx1)
            .unwrap_or_else(|| panic!("{label}: description caption"));

        // AC1: ONE band — cluster the four centres (v594 idiom, 6 px).
        let mut bands: Vec<f32> = Vec::new();
        for r in [filter, hint, count, caption] {
            if !bands.iter().any(|b| (b - r.center().y).abs() < 6.0) {
                bands.push(r.center().y);
            }
        }
        // AC3: the wrapped row never grows past a few text lines, and the
        // list starts below it (no overlap with the header at any screen).
        let row_top = filter.min.y.min(hint.min.y).min(count.min.y).min(caption.min.y);
        let row_bot = filter.max.y.max(hint.max.y).max(count.max.y).max(caption.max.y);
        let list_top = v1011_find(&texts, "preset name", wx0, wx1)
            .unwrap_or_else(|| panic!("{label}: first list widget"));
        assert!(
            list_top.min.y >= row_bot - 1.0,
            "{label}: the list starts under the header row ({list_top:?} vs {row_bot})"
        );

        if label == "default" {
            // 3 bands -> 1: filter + box + count + caption share ONE row.
            assert_eq!(
                bands.len(),
                1,
                "default: header = ONE wrapped row, got {bands:?} ({filter:?} {hint:?} {count:?} {caption:?})"
            );
            // The retired separator leaves no trace between row and list:
            // no separator-family LineSegment in the header->list band,
            // window-width-capped (main-window bands are Rects / full-width).
            let band_lo = row_top - 8.0;
            let band_hi = list_top.min.y + 4.0;
            let stray: Vec<egui::Rect> = seps
                .iter()
                .filter(|r| {
                    r.center().y >= band_lo
                        && r.center().y <= band_hi
                        && r.center().x >= wx0
                        && r.center().x <= wx1
                        && r.width() <= (wx1 - wx0) + 40.0
                })
                .copied()
                .collect();
            assert!(
                stray.is_empty(),
                "default: the caption/list separator is retired; stray: {stray:?}"
            );
            // AC2: reclaimed px — the list top moved UP vs the 3-band
            // layout (measured 232.5 before, 222.5 after at default).
            assert!(
                list_top.min.y <= 226.0,
                "default: list top regrew past the reclaimed band ({list_top:?}; 3-band layout was 232.5)"
            );
            eprintln!(
                "v1011 {label}: row {:.1}..{:.1} bands={bands:?} list_top {:.1} seps_in_band {}",
                row_top,
                row_bot,
                list_top.min.y,
                stray.len()
            );
        } else {
            // Minimum screen: the window clamps but the row stays one band
            // (<= 3 wrapped text lines) and nothing overlaps.
            assert!(
                row_bot - row_top <= 50.0,
                "min: header row regrew past 3 wrapped lines ({:.1}..{:.1})",
                row_top,
                row_bot
            );
            eprintln!(
                "v1011 {label}: row {:.1}..{:.1} bands={bands:?} list_top {:.1}",
                row_top,
                row_bot,
                list_top.min.y
            );
        }

        // AC3 (both screens): the four header controls never paint over
        // each other — checked on the glyph meshes of the SAME settled
        // frame, grouped per control. A wrapped galley's bbox spans the
        // whole line, and main-window content legitimately sits BEHIND a
        // floating window (z-order), so only same-surface control pairs
        // are comparable; rows within one galley never overlap.
        let group = |needle: &str| -> Vec<egui::Rect> {
            meshes
                .iter()
                .filter(|(t, _)| t.contains(needle))
                .flat_map(|(_, rs)| rs.iter().copied())
                .filter(|r| {
                    r.center().x >= wx0
                        && r.center().x <= wx1
                        && r.center().y >= row_top - 4.0
                        && r.center().y <= row_bot + 4.0
                })
                .collect()
        };
        let groups = [
            ("filter", group("filter")),
            ("box", group("parameter name")),
            ("count", group("2 params")),
            ("caption", group("no window of its own")),
        ];
        for (i, (na, a)) in groups.iter().enumerate() {
            assert!(
                !a.is_empty(),
                "{label}: {na} control painted no glyphs in the header band"
            );
            for (nb, b) in &groups[(i + 1)..] {
                for ra in a {
                    for rb in b {
                        assert!(
                            !ra.intersects(*rb),
                            "{label}: header controls overlap: {na} {ra:?} vs {nb} {rb:?}"
                        );
                    }
                }
            }
        }
    }
}
