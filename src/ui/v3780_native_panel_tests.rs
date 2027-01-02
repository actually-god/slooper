//! Drive the immediate viewport path even on runners without a window server.
use super::tests::{headless_app, moved, test_time};
use super::*;
use egui::{Event, Pos2, Rect, ViewportId, pos2, vec2};
use std::{cell::RefCell, rc::Rc};

#[derive(Default)]
struct Display {
    events: Vec<Event>,
    close: bool,
    child: Vec<(String, Pos2)>,
    id: Option<ViewportId>,
    position: Option<Pos2>,
}

fn visible(mut out: egui::FullOutput) -> Vec<(String, Pos2)> {
    out.textures_delta.clear();
    out.shapes.iter().filter_map(|s| {
        let egui::Shape::Text(t) = &s.shape else { return None };
        let p = t.pos + t.galley.rect.center().to_vec2();
        s.clip_rect.contains(p).then(|| (t.galley.text().into(), p))
    }).collect()
}

fn button(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }
}

fn round_trip(docked: bool) {
    let ctx = egui::Context::default();
    ctx.set_embed_viewports(false);
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    let display = Rc::new(RefCell::new(Display::default()));
    let second = display.clone();
    // Like eframe, give the child its own input. The compositor may have
    // moved it to a negative screen origin since the drop.
    egui::Context::set_immediate_viewport_renderer(move |ctx, mut vp| {
        let mut d = second.borrow_mut();
        assert_eq!(vp.ids.parent, ViewportId::ROOT);
        assert_ne!(vp.ids.this, ViewportId::ROOT);
        assert_eq!(*d.id.get_or_insert(vp.ids.this), vp.ids.this);
        d.position = vp.builder.position;
        let size = vec2(540.0, 640.0);
        let mut input = egui::RawInput {
            viewport_id: vp.ids.this,
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            events: std::mem::take(&mut d.events),
            time: Some(test_time()),
            ..Default::default()
        };
        let info = input.viewports.entry(vp.ids.this).or_default();
        info.parent = Some(vp.ids.parent);
        info.inner_rect = Some(Rect::from_min_size(pos2(-1700.0, 90.0), size));
        if d.close { info.events.push(egui::ViewportEvent::Close); }
        d.child = visible(ctx.run_ui(input, |ui| (vp.viewport_ui_cb)(ui)));
    });
    let mut app = headless_app(if docked { "v3780dock" } else { "v3780float" });
    app.show_rack = true;
    app.show_mixer = false;
    app.show_master = false;
    app.show_binds = false;
    app.show_midi = false;
    app.side_wins.dock[0] = [i16::from(docked), 0, 0];
    app.side_wins.rack = [360.0, 200.0, 500.0, 450.0];
    let frame = |app: &mut App, events: Vec<Event>, child: Vec<Event>| {
        display.borrow_mut().child.clear();
        display.borrow_mut().events = child;
        let size = vec2(1440.0, 853.0);
        let mut input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            events, time: Some(test_time()), ..Default::default()
        };
        if !docked {
            input.viewports.entry(ViewportId::ROOT).or_default().inner_rect =
                Some(Rect::from_min_size(pos2(180.0, 60.0), size));
        }
        visible(ctx.run_ui(input, |ui| { app.handle_shortcuts(ui.ctx()); app.ui_root(ui); }))
    };
    for _ in 0..5 { frame(&mut app, vec![], vec![]); }
    let root = frame(&mut app, vec![], vec![]);
    let from = root.iter().find(|(t, _)| t == "ASSET RACK").expect("rack title").1;
    let to = pos2(1800.0, 260.0);
    frame(&mut app, vec![moved(from), button(from, true)], vec![]);
    frame(&mut app, vec![moved(to)], vec![]);
    assert_eq!(app.free_drag.map(|d| d.0), Some(0));
    frame(&mut app, vec![button(to, false)], vec![]);
    let root = frame(&mut app, vec![], vec![]);
    let count = |v: &[(String, Pos2)]| v.iter().filter(|(t, _)| t == "+ folder").count();
    assert_eq!(count(&display.borrow().child), 1, "one live rack on second display");
    assert_eq!(count(&root), 0);
    assert!(!over_side_window(&app, from));
    if docked {
        assert!(display.borrow().position.is_none(), "let Wayland place the child");
    } else {
        assert!(display.borrow().position.unwrap().x > 1620.0, "desktop coordinates");
    }
    let click = |app: &mut App, p| {
        frame(app, vec![], vec![moved(p), button(p, true)]);
        frame(app, vec![], vec![button(p, false)]);
    };
    let group = display.borrow().child.iter().find(|(t, _)| t.starts_with("group: ")).unwrap().1;
    let before = app.rack_group_by_dir;
    click(&mut app, group);
    assert_ne!(app.rack_group_by_dir, before);
    let modifiers = egui::Modifiers::COMMAND;
    frame(&mut app, vec![], vec![Event::ModifiersChanged(modifiers), Event::Key {
        key: egui::Key::F, physical_key: None, pressed: true, repeat: false, modifiers,
    }]);
    for text in ["br", "ass"] {
        frame(&mut app, vec![], vec![Event::ModifiersChanged(egui::Modifiers::NONE), Event::Text(text.into())]);
    }
    assert_eq!(app.rack_search.as_ref().unwrap().query, "brass");
    if docked {
        display.borrow_mut().close = true;
        frame(&mut app, vec![], vec![]);
    } else {
        let dock = display.borrow().child.iter().find(|(t, _)| t == "dock").unwrap().1;
        click(&mut app, dock);
    }
    let root = frame(&mut app, vec![], vec![]);
    assert!(is_docked(&app, 0) && app.show_rack);
    assert!(display.borrow().child.is_empty());
    assert_eq!(count(&root), 1);
    assert_ne!(app.rack_group_by_dir, before);
    assert_eq!(app.rack_search.as_ref().unwrap().query, "brass");
    // Leave search open. A second trip through the in-app float must
    // not register the same TextEdit in both dock and float layers.
    frame(&mut app, vec![Event::Text("es".into())], vec![]);
    assert_eq!(app.rack_search.as_ref().unwrap().query, "brasses");
    let float = root.iter().find(|(t, _)| t == "float").unwrap().1;
    frame(&mut app, vec![moved(float), button(float, true)], vec![]);
    frame(&mut app, vec![button(float, false)], vec![]);
    assert!(!is_docked(&app, 0));
    let root = frame(&mut app, vec![], vec![]);
    assert_eq!(count(&root), 1);
}

#[test]
fn v3780_float_to_second_display_and_dock() { round_trip(false); }

#[test]
fn v3780_dock_to_compositor_placed_window_and_close() { round_trip(true); }
