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
    /// eframe still has the window: it was in the last frame's output.
    alive: bool,
    /// How often the main window was asked to take the focus.
    focused: usize,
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

fn native_display() -> (egui::Context, Rc<RefCell<Display>>) {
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
        let size = vp.builder.inner_size.unwrap();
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
    (ctx, display)
}

fn round_trip(docked: bool) {
    let (ctx, display) = native_display();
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
        let alive = display.borrow().alive;
        if let Some(id) = display.borrow().id.filter(|_| alive) {
            input.viewports.entry(id).or_default();
        }
        let out = ctx.run_ui(input, |ui| { app.handle_shortcuts(ui.ctx()); app.ui_root(ui); });
        let focus = out.viewport_output[&ViewportId::ROOT].commands.contains(&egui::ViewportCommand::Focus);
        let listed = display.borrow().id.is_some_and(|id| out.viewport_output.contains_key(&id));
        display.borrow_mut().alive = listed;
        display.borrow_mut().focused += focus as usize;
        let labels = visible(out);
        // v4110: KWin can drop the focus with a window that is still there.
        assert!(!focus || !alive, "asked for only once the panel's window is gone");
        labels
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
    for _ in 0..3 { frame(&mut app, vec![], vec![]); }
    let root = frame(&mut app, vec![], vec![]);
    assert_eq!(display.borrow().focused, 1, "the main window takes the focus once");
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

fn graph_item(items: &[(String, Pos2)], name: &str) -> Pos2 {
    let mut hits = items.iter().filter(|(t, _)| t == name);
    let p = hits.next().unwrap_or_else(|| panic!("missing {name}")).1;
    assert!(hits.next().is_none(), "duplicate {name}");
    p
}

#[test]
fn v3840_igraph_outside_tracks_edits_and_closes_once() {
    let (ctx, display) = native_display();
    let mut app = headless_app("v3840graph");
    app.igraph_os_windows = false; // live view even on WASAPI hosts
    super::tests::dock_settings(&mut app);
    app.sett_filter = "audio ports".into();
    app.avail_in = vec![PortInfo { name: "peer:send3".into(), client: "peer".into() }];
    app.handle_evt(crate::audio::Evt::Graph(igraph_view::tests::mock_snapshot()));
    let frame = |app: &mut App, events, child| {
        display.borrow_mut().child.clear();
        display.borrow_mut().events = child;
        let size = vec2(1440.0, 853.0);
        let mut input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            events, time: Some(test_time()), ..Default::default()
        };
        input.viewports.entry(ViewportId::ROOT).or_default().inner_rect =
            Some(Rect::from_min_size(pos2(180.0, 60.0), size));
        let out = ctx.run_ui(input, |ui| { app.handle_shortcuts(ui.ctx()); app.ui_root(ui); });
        let focus = out.viewport_output[&ViewportId::ROOT].commands.iter()
            .any(|c| matches!(c, egui::ViewportCommand::Focus));
        (visible(out), focus)
    };
    let click = |app: &mut App, name: &str, child: bool| {
        let (root, _) = frame(app, vec![], vec![]);
        let p = if child { graph_item(&display.borrow().child, name) } else { graph_item(&root, name) };
        for events in [vec![moved(p), button(p, true)], vec![button(p, false)]] {
            if child { frame(app, vec![], events); } else { frame(app, events, vec![]); }
        }
    };
    for _ in 0..4 { frame(&mut app, vec![], vec![]); }
    click(&mut app, "Routing Graph", false);
    for _ in 0..3 { frame(&mut app, vec![], vec![]); }
    let from = graph_item(&frame(&mut app, vec![], vec![]).0, "Instance routing");
    let to = pos2(1960.0, 250.0);
    frame(&mut app, vec![moved(from), button(from, true)], vec![]);
    frame(&mut app, vec![moved(to)], vec![]);
    frame(&mut app, vec![button(to, false)], vec![]);
    let (root, _) = frame(&mut app, vec![], vec![]);
    assert!(display.borrow().position.is_some_and(|p| p.x > 1620.0), "expected external graph");
    assert!(!root.iter().any(|(t, _)| t == "MIDI wires"));
    graph_item(&display.borrow().child, "slooper-115");
    click(&mut app, "MIDI wires", true);
    assert!(app.igraph_show_midi);
    // Graph is a monitor: patching stays in Settings (INTER-INSTANCE §3).
    click(&mut app, "send3", false);
    click(&mut app, "Apply Selection", false);
    assert!(app.applied_ports.as_ref().unwrap().0.iter().any(|p| p == "peer:send3"));
    click(&mut app, "Refresh", true);
    assert!(app.status.contains("re-reading"));
    let mut next = igraph_view::tests::mock_snapshot();
    next.nodes[1].client = "peer".into();
    app.handle_evt(crate::audio::Evt::Graph(next));
    frame(&mut app, vec![], vec![]);
    graph_item(&display.borrow().child, "peer");
    graph_item(&display.borrow().child, "MIDI wires");
    assert!(display.borrow().child.iter().any(|(t, _)| t == "midi_in"));
    display.borrow_mut().close = true;
    assert!(frame(&mut app, vec![], vec![]).1, "return focus to root");
    assert!(!app.igraph_open && app.status.contains("graph reads stopped"));
    display.borrow_mut().close = false;
    frame(&mut app, vec![], vec![]);
    assert!(display.borrow().child.is_empty());
    click(&mut app, "Routing Graph", false);
    for _ in 0..3 { frame(&mut app, vec![], vec![]); }
    let (root, _) = frame(&mut app, vec![], vec![]);
    graph_item(&root, "MIDI wires");
    graph_item(&root, "peer");
    assert!(app.igraph_show_midi && display.borrow().child.is_empty());
}

#[test]
fn v3780_float_to_second_display_and_dock() { round_trip(false); }

#[test]
fn v3780_dock_to_compositor_placed_window_and_close() { round_trip(true); }

#[test]
fn v3830_external_confirmation_is_one_modal_decision() {
    let (ctx, display) = native_display();
    let mut app = headless_app("v3830confirm");
    let path = app.rack[0].files[0].path.clone();
    let asset = app.ensure_asset(&path).unwrap() as u32;
    for k in 1..=2 {
        app.arr.add_lane(0);
        app.arr.insert(0, k, crate::arrange::Clip::new(asset, 0));
    }
    let frame = |app: &mut App, events, child| {
        display.borrow_mut().child.clear();
        display.borrow_mut().events = child;
        let size = vec2(1440.0, 853.0);
        let mut input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            events, time: Some(test_time()), ..Default::default()
        };
        input.viewports.entry(ViewportId::ROOT).or_default().inner_rect =
            Some(Rect::from_min_size(pos2(180.0, 60.0), size));
        let out = ctx.run_ui(input, |ui| { app.handle_shortcuts(ui.ctx()); app.ui_root(ui); });
        let focused = out.viewport_output[&ViewportId::ROOT].commands.contains(&egui::ViewportCommand::Focus);
        (visible(out), focused)
    };
    let at = |v: &[(String, Pos2)], label: &str| {
        v.iter().rev().find(|(s, _)| s == label).unwrap_or_else(|| panic!("missing {label}")).1
    };
    let click = |app: &mut App, p| {
        frame(app, vec![moved(p), button(p, true)], vec![]);
        frame(app, vec![button(p, false)], vec![]);
    };
    let count = |v: &[(String, Pos2)]| v.iter().filter(|(s, _)| s == "Never warn again").count();
    for cancel in [true, false] {
        for _ in 0..4 { frame(&mut app, vec![], vec![]); }
        let root = frame(&mut app, vec![], vec![]).0;
        let minus = at(&root, "-");
        let plus = root.iter().filter(|(s, _)| s == "+")
            .min_by(|a, b| a.1.distance(minus).total_cmp(&b.1.distance(minus))).unwrap().1;
        click(&mut app, minus);
        frame(&mut app, vec![], vec![]);
        let root = frame(&mut app, vec![], vec![]).0;
        assert_eq!(count(&root), 1);
        assert!(display.borrow().child.is_empty());
        let from = at(&root, "Remove child track?");
        assert!((from.x - 720.0).abs() < 2.0, "open centered, not at the last drop: {from:?}");
        let to = pos2(1910.0, 280.0);
        frame(&mut app, vec![moved(from), button(from, true)], vec![]);
        frame(&mut app, vec![moved(to)], vec![]);
        frame(&mut app, vec![button(to, false)], vec![]);
        let root = frame(&mut app, vec![], vec![]).0;
        assert_eq!(count(&display.borrow().child), 1, "outside drop must hand off the dialog");
        assert_eq!(count(&root), 0);
        assert!(display.borrow().position.unwrap().x > 1620.0);
        let was_on = app.backend.engine.transport_on();
        frame(&mut app, vec![Event::Key {
            key: egui::Key::Space, physical_key: None, pressed: true, repeat: false, modifiers: Default::default(),
        }], vec![]);
        assert_eq!(app.backend.engine.transport_on(), was_on);
        click(&mut app, plus);
        assert_eq!(app.arr.tracks[0].lanes.len(), 3, "background blocked");
        let yes = at(&display.borrow().child, "Remove");
        frame(&mut app, vec![], vec![moved(yes), button(yes, true)]);
        // A simultaneous OS close must win over a destructive button release.
        display.borrow_mut().close = cancel;
        assert!(frame(&mut app, vec![], vec![button(yes, false)]).1, "return focus to owner");
        display.borrow_mut().close = false;
        assert!(app.pending_confirm.is_none());
        assert!(app.status.contains(if cancel { "nothing was removed" } else { "child lane removed" }));
        for _ in 0..2 {
            assert_eq!(count(&frame(&mut app, vec![], vec![]).0), 0);
            assert!(display.borrow().child.is_empty());
            assert_eq!(app.arr.tracks[0].lanes.len(), if cancel { 3 } else { 2 });
        }
        if !cancel {
            click(&mut app, plus);
            assert_eq!(app.arr.tracks[0].lanes.len(), 3, "background live again");
        }
    }
}
