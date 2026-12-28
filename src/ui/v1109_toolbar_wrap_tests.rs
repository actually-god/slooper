// Audit the shipped registry, including commands that are disabled in this rig.
#[test]
fn v1109_main_toolbar_wraps_the_full_roster_in_the_docked_arranger() {
    use egui::{accesskit::Role, epaint::Shape, pos2, vec2, PointerButton, Rect};

    let (mut app, ctx) = v1101_toolbar_app("v1109-wrap");
    let labels = main_toolbar::show_all_for_layout_test(&mut app);
    app.side_wins.dock[0] = [1, 0, 0];
    app.side_wins.dock[3] = [1, 1, 0];
    app.side_wins.rack[2] = 225.0;
    app.side_wins.mixer[2] = 285.0;
    set_visible(&mut app, 0, true);
    set_visible(&mut app, 3, true);
    app.sel_asset = Some(app.arr.tracks[0].lanes[0].clips[0].asset as usize);
    app.sample_rate = 48_000;
    app.preview_enabled = false;

    let draw = |app: &mut App, width, events| {
        ctx.run_ui(egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(width, 480.0))),
            time: Some(test_time()),
            events,
            ..Default::default()
        }, |ui| app.ui_root(ui))
    };
    let measure = |app: &mut App, width: f32, scrolling: bool, inline: bool, wraps: bool| {
        let mut out = draw(app, width, vec![]);
        out.textures_delta.clear();
        let tree = out.platform_output.accesskit_update.take().expect("accessibility enabled");
        let ruler = app.ruler_rect.expect("arranger ruler");
        let (content, view): (egui::Vec2, egui::Vec2) = ctx.data(|d| d.get_temp(egui::Id::new(TOOLBAR_SCROLL_EXTENT))).unwrap();
        assert_eq!(content.x > view.x + 1.0, scrolling, "{width}: v512 grid-controls scroll extent");
        assert!(ruler.left() > 150.0 && ruler.right() < width - 150.0, "{width}: both side docks reserve space: {ruler:?}");
        let galley = |prefix: &str| {
            out.shapes.iter().find_map(|cs| match &cs.shape {
                Shape::Text(t) if t.galley.text().starts_with(prefix) && ruler.x_range().contains(t.pos.x) => {
                    let r = t.galley.rect.translate(t.pos.to_vec2());
                    cs.clip_rect.contains(r.center()).then_some(r)
                }
                _ => None,
            }).unwrap_or_else(|| panic!("{width}: no painted {prefix:?} in the arranger"))
        };
        let clip = galley("split-test ·");
        let sample = galley("Edit sample");
        let grid = galley("Automation");
        assert!(sample.bottom() < ruler.top() && clip.bottom() < ruler.top());
        let button = |label| {
            let mut hits = tree.nodes.iter().filter_map(|(_, node)| {
                if node.role() != Role::Button || node.label() != Some(label) {
                    return None;
                }
                let b = node.bounds()?;
                let r = Rect::from_min_max(pos2(b.x0 as f32, b.y0 as f32), pos2(b.x1 as f32, b.y1 as f32));
                (ruler.x_range().intersects(r.x_range()) && r.top() < ruler.top()).then_some(r)
            });
            let hit = hits.next().unwrap_or_else(|| panic!("{width}: missing arranger target {label:?}"));
            assert!(hits.next().is_none(), "{width}: duplicate arranger target {label:?}");
            hit
        };
        let icons: Vec<_> = labels.iter().map(|&label| button(label)).collect();
        let first = *icons.first().expect("the full action roster is visible");
        let mut prior: Option<Rect> = None;
        for (&label, r) in labels.iter().zip(&icons) {
            assert!((r.width() - r.height()).abs() < 0.1, "{width}: {label} is not square: {r:?}");
            assert!(r.left() >= ruler.left() && r.right() <= ruler.right(), "{width}: {label} outside the docked arranger: {r:?} vs {ruler:?}");
            assert!(r.bottom() < clip.top().min(sample.top()), "{width}: {label} overlaps the clip/sample controls: {r:?}");
            if let Some(prior) = prior {
                assert!(r.top() > prior.bottom() || ((r.top() - prior.top()).abs() < 1.0 && r.left() > prior.right()),
                        "{width}: {label} overlaps or changes order: {prior:?}, {r:?}");
            }
            assert!(out.shapes.iter().any(|cs| {
                let vector = match &cs.shape {
                    Shape::LineSegment { .. } | Shape::Path(_) | Shape::Circle(_) => true,
                    Shape::Rect(rect) => rect.stroke.width > 0.0,
                    _ => false,
                };
                vector && r.shrink(1.0).contains_rect(cs.shape.visual_bounding_rect())
                    && cs.clip_rect.contains_rect(*r)
                    && cs.clip_rect.left() >= ruler.left()
                    && cs.clip_rect.right() <= ruler.right()
            }), "{width}: {label} must paint with its full target inside the toolbar fence: {r:?}");
            prior = Some(*r);
        }
        assert_eq!(first.y_range().intersects(grid.y_range()), inline,
                   "{width}: first icon {first:?} relative to the grid-controls row {grid:?}");
        assert_eq!(icons.last().unwrap().top() > first.bottom(), wraps,
                   "{width}: expected wrapping={wraps}: icons {icons:?}");
        // The ruler can be wider than the clipped toolbar at the docked
        // width floor. Read the last icon's actual paint fence for its tail.
        let last = *icons.last().unwrap();
        let fence = out.shapes.iter().filter(|cs| {
            cs.clip_rect.contains_rect(last)
                && last.shrink(1.0).contains_rect(cs.shape.visual_bounding_rect())
        }).map(|cs| cs.clip_rect.right()).reduce(f32::min).expect("last icon paint fence");
        (first, icons, clip, sample, fence)
    };

    let wide = measure(&mut app, 2500.0, false, true, false);
    measure(&mut app, 1980.0, false, true, true);
    let narrow = measure(&mut app, 780.0, true, false, true);
    let audition = labels.iter().position(|&label| label == "Audition asset").unwrap();
    let target = narrow.1[audition];
    assert!(target.top() > narrow.0.bottom());
    let p = target.center();
    for events in [vec![moved(p)], vec![btn(p, PointerButton::Primary, true)],
                   vec![btn(p, PointerButton::Primary, false)]] {
        draw(&mut app, 780.0, events).textures_delta.clear();
    }
    assert_eq!(app.status, "audition: click-audition is off in Settings", "a wrapped icon invokes its action");
    assert_eq!(measure(&mut app, 2500.0, false, true, false), wide, "widening restores the original flow");

    // Full-band menu audit: hit actual inter-button space, a wrapped icon,
    // and the unused tail of a wrapped row in the dock-squeezed scroll path.
    let narrow = measure(&mut app, 780.0, true, false, true);
    let (first, second) = (narrow.1[0], narrow.1[1]);
    assert!(first.y_range().intersects(second.y_range()) && first.right() < second.left());
    let gap = pos2((first.right() + second.left()) * 0.5, first.center().y);
    let last = *narrow.1.last().unwrap();
    assert!(last.top() > first.bottom() && narrow.4 - last.right() > 4.0);
    let tail = pos2((last.right() + narrow.4) * 0.5, last.center().y);
    let picker = egui::Id::new("main_toolbar_tool_picker");
    let click = |app: &mut App, p, button| {
        for events in [vec![moved(p)], vec![btn(p, button, true)], vec![btn(p, button, false)], vec![]] {
            draw(app, 780.0, events).textures_delta.clear();
        }
    };
    for p in [gap, narrow.1[audition].center(), tail] {
        click(&mut app, p, PointerButton::Secondary);
        assert!(egui::Popup::is_id_open(&ctx, picker), "right-click at {p:?} opens the picker; gap={gap:?}, icon={:?}, tail={tail:?}, layer={:?}, popup={}", narrow.1[audition], ctx.layer_id_at(p), egui::Popup::is_any_open(&ctx));
        assert_eq!(egui::Popup::position_of_id(&ctx, picker), Some(p), "menu is anchored to the opening click");
        click(&mut app, pos2(1.0, 1.0), PointerButton::Primary);
        assert!(!egui::Popup::is_id_open(&ctx, picker));
    }
}
