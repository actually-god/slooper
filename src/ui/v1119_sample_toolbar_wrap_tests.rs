// Overflow fixtures go through the same registry and frame as Reverse.
// Capture and dispatch at the SAME size so a picker click cannot land on a
// galley from a differently wrapped row.
#[test]
fn v1119_sample_toolbar_reflows_inside_the_docked_header() {
    fn frame_at(
        app: &mut App,
        ctx: &egui::Context,
        size: egui::Vec2,
        events: Vec<egui::Event>,
    ) -> Vec<(String, egui::Rect, egui::Rect)> {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            time: Some(test_time()),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
        let text = out.shapes.iter().filter_map(|shape| {
            let egui::epaint::Shape::Text(t) = &shape.shape else { return None };
            Some((t.galley.text().to_owned(), t.galley.rect.translate(t.pos.to_vec2()), shape.clip_rect))
        }).collect();
        drop(ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point));
        out.textures_delta.clear();
        text
    }

    let (mut app, ctx, asset, key) = v1105_selected_sample("v1119-sample-wrap");
    let export_name = format!("{} (edit)", app.assets[asset as usize].name);
    // Keep the right-docked mixer, hide unrelated windows. Its reserved space
    // is large enough that a viewport-width calculation would visibly fail.
    for i in 0..win_count(&app) {
        if i != 3 {
            set_visible(&mut app, i, false);
        }
    }
    assert!(win_visible(&app, 3) && is_docked(&app, 3) && dock_edge(&app, 3) == 1);
    // v3020: the edge keeps the width it shared with MASTER OUT. Use the
    // mixer's own default, which this layout is measured against.
    app.dock_thick = Default::default();
    app.side_wins.mixer[2] = def_w(3);
    let fixture = sample_header_tools::wrap_test_tools(&ctx);
    // Enable in reverse insertion order; layout order belongs to the registry.
    app.sample_header_tools.extend(fixture.iter().rev().map(|t| t.id.to_owned()));
    app.sample_header_tools.insert("reverse".to_owned());
    app.sample_header_tools.insert("save-as-new-asset".to_owned());

    let mut wide: Vec<egui::Rect> = Vec::new();
    for size in [egui::vec2(1440.0, 853.0), egui::vec2(780.0, 480.0), egui::vec2(1440.0, 853.0)] {
        frame_at(&mut app, &ctx, size, vec![]);
        let text = frame_at(&mut app, &ctx, size, vec![]);
        let ruler = app.ruler_rect.expect("ruler painted");
        let dock_left = app.dock_rects[3][0];
        assert!(dock_left > 0.0 && dock_left < size.x, "right dock must reserve width");
        let find = |label| {
            text.iter().filter(|(s, r, _)| {
                s == label && r.min.x >= ruler.min.x - 0.5 && r.min.x < dock_left && r.max.y <= ruler.min.y
            }).map(|(_, rect, clip)| (*rect, *clip)).next()
                .unwrap_or_else(|| {
                    let row: Vec<_> = text.iter().filter(|(_, rect, _)| {
                        rect.min.x < dock_left && rect.min.y >= ruler.min.y - 85.0 && rect.min.y < ruler.max.y
                    }).collect();
                    panic!("{size:?}: missing header {label:?}; ruler {ruler:?}, dock x={dock_left}; nearby galleys: {row:?}")
                })
        };
        let labels: Vec<&str> = ["Edit sample", "sample", "reverse", export_name.as_str(), "save as new asset"].into_iter()
            .chain(fixture.iter().flat_map(|t| [t.label, t.help]))
            .collect();
        let rects: Vec<_> = labels.iter().map(|label| {
            let (r, clip) = find(*label);
            assert!(clip.expand(0.5).contains_rect(r) && r.max.x <= dock_left + 0.5,
                "{size:?}: {label} {r:?} clipped by {clip:?} or dock at {dock_left}");
            r
        }).collect();
        for rect in [find("gain").0, find("fade in").0, find("fade out").0] {
            assert!(rects.iter().all(|r| !r.intersects(rect)), "sample group overlaps clip properties");
        }
        for (i, pair) in rects.windows(2).enumerate() {
            let [a, b] = [pair[0], pair[1]];
            assert!(a.max.y <= b.min.y || a.max.x <= b.min.x,
                "{size:?}: {} {a:?} / {} {b:?} out of order or overlapping", labels[i], labels[i + 1]);
        }
        assert!(rects[3].y_range().intersects(rects[4].y_range()),
            "{size:?}: the export name and button must wrap together");
        let last = *rects.last().unwrap();
        assert!(last.min.y > rects[0].max.y, "{size:?}: fixture must force an overflow row");
        if size.x == 780.0 {
            assert!(last.min.y - rects[0].min.y > wide.last().unwrap().min.y - wide[0].min.y,
                "dock-constrained narrow window must produce more sample rows");
            // RMB the last tool, not the fixed caption: it must still be
            // reachable on its overflow row and leave the audio edit alone.
            let picked_tools = app.sample_header_tools.clone();
            let target = last.center();
            frame_at(&mut app, &ctx, size, vec![moved(target)]);
            frame_at(&mut app, &ctx, size, vec![btn(target, egui::PointerButton::Secondary, true)]);
            frame_at(&mut app, &ctx, size, vec![btn(target, egui::PointerButton::Secondary, false)]);
            let opened = frame_at(&mut app, &ctx, size, vec![]);
            assert!(opened.iter().any(|(s, _, _)| s == "sample tools"), "wrapped tool opens the picker");
            assert!(!app.sample_edits.contains_key(&key), "right-click is not a sample edit");
            // Popup placement can cover the caption when the checklist grows.
            // Dismiss without clicking any checklist row before remeasuring.
            frame_at(&mut app, &ctx, size, vec![
                key_ev(egui::Key::Escape, egui::Modifiers::NONE),
                key_up(egui::Key::Escape, egui::Modifiers::NONE),
            ]);
            let closed = frame_at(&mut app, &ctx, size, vec![]);
            assert!(!closed.iter().any(|(s, _, _)| s == "sample tools"), "Escape dismisses the picker");
            assert_eq!(app.sample_header_tools, picked_tools, "dismissal must not toggle tools");
        } else if wide.is_empty() {
            wide = rects;
        } else {
            assert_eq!(rects, wide, "resizing back reclaims the exact original rows");
        }
    }
}
