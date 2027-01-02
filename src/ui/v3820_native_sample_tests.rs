//! The sample editor is not a dock slot. Drive its real title bar and
//! give its immediate viewport independent pointer and keyboard input.
use super::tests::{clear_canvas, moved, test_time, v377_rig};
use super::*;
use egui::{Event, Pos2, Rect, ViewportId, pos2, vec2};
use std::{cell::RefCell, rc::Rc};

#[derive(Default)]
struct Child {
    events: Vec<Event>,
    close: bool,
    id: Option<ViewportId>,
    labels: Vec<(String, Pos2)>,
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

#[test]
fn v3820_sample_title_drop_keeps_one_editor_and_one_history() {
    let (mut app, ctx, clip) = v377_rig("v3820");
    clear_canvas(&mut app);
    app.sel_clips = vec![(0, 0, 0)];
    let k = clip.asset as usize;
    let key = app.assets[k].edit_key(k);
    let title = format!("Edit sample — {}", app.assets[k].name);
    ctx.set_embed_viewports(false);
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    let child = Rc::new(RefCell::new(Child::default()));
    let renderer = child.clone();
    let expected = title.clone();
    egui::Context::set_immediate_viewport_renderer(move |ctx, mut vp| {
        let mut c = renderer.borrow_mut();
        assert_eq!(vp.ids.parent, ViewportId::ROOT);
        assert_ne!(vp.ids.this, ViewportId::ROOT);
        assert_eq!(*c.id.get_or_insert(vp.ids.this), vp.ids.this);
        assert_eq!(vp.builder.title.as_ref(), Some(&expected));
        assert!(vp.builder.position.unwrap().x > 1620.0, "beyond root in desktop coordinates");
        let mut input = egui::RawInput {
            viewport_id: vp.ids.this,
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vp.builder.inner_size.unwrap())),
            time: Some(test_time()), events: std::mem::take(&mut c.events), ..Default::default()
        };
        let info = input.viewports.entry(vp.ids.this).or_default();
        info.parent = Some(vp.ids.parent);
        if c.close { info.events.push(egui::ViewportEvent::Close); }
        c.labels = visible(ctx.run_ui(input, |ui| (vp.viewport_ui_cb)(ui)));
    });
    let frame = |app: &mut App, events, external| {
        child.borrow_mut().labels.clear();
        child.borrow_mut().events = external;
        let size = vec2(1440.0, 853.0);
        let mut raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            time: Some(test_time()), events, ..Default::default()
        };
        raw.viewports.entry(ViewportId::ROOT).or_default().inner_rect =
            Some(Rect::from_min_size(pos2(180.0, 60.0), size));
        let out = ctx.run_ui(raw, |ui| { app.handle_shortcuts(ui.ctx()); app.ui_root(ui); });
        let focus = out.viewport_output[&ViewportId::ROOT].commands.contains(&egui::ViewportCommand::Focus);
        (visible(out), focus)
    };
    let idle = |app: &mut App| frame(app, vec![], vec![]).0;
    let open = |app: &mut App| {
        let at = idle(app).into_iter().find(|(t, _)| t == "Edit sample").expect("selected clip").1;
        frame(app, vec![moved(at), button(at, true)], vec![]);
        frame(app, vec![button(at, false)], vec![]);
        for _ in 0..3 { idle(app); }
        assert_eq!(app.sample_edit_win.as_ref(), Some(&key));
    };
    idle(&mut app);
    open(&mut app);
    let from = idle(&mut app).into_iter().find(|(t, _)| t == &title).expect("title").1;
    let to = pos2(2060.0, 250.0);
    frame(&mut app, vec![moved(from), button(from, true)], vec![]);
    frame(&mut app, vec![moved(to)], vec![]);
    frame(&mut app, vec![button(to, false)], vec![]);
    idle(&mut app);
    let root = idle(&mut app);
    let count = |labels: &[(String, Pos2)]| labels.iter().filter(|(t, _)| t == "reverse").count();
    assert_eq!(count(&child.borrow().labels), 1, "one external editor after title drop");
    assert_eq!(count(&root), 0);
    open(&mut app); // asking for the same sample again cannot fork the editor
    assert_eq!(count(&idle(&mut app)), 0);
    assert_eq!(count(&child.borrow().labels), 1);
    let at = child.borrow().labels.iter().find(|(t, _)| t == "reverse").unwrap().1;
    frame(&mut app, vec![], vec![moved(at), button(at, true)]);
    frame(&mut app, vec![], vec![button(at, false)]);
    idle(&mut app);
    assert!(app.sample_edits[&key].reverse);
    let start = app.se_geom.unwrap().fade_endpoints()[0];
    frame(&mut app, vec![], vec![moved(start), button(start, true)]);
    for dx in [40.0, 80.0, 120.0] {
        frame(&mut app, vec![], vec![moved(start + vec2(dx, 0.0))]);
    }
    frame(&mut app, vec![], vec![button(start + vec2(120.0, 0.0), false)]);
    idle(&mut app);
    assert!(app.sample_edits[&key].fade_in_ms > 0.0);
    assert_eq!(app.hist.undo_len(), 2, "one checkbox and one continuous fade drag");
    let mods = egui::Modifiers { ctrl: true, command: true, ..Default::default() };
    for (keycode, faded) in [(egui::Key::Z, false), (egui::Key::Y, true)] {
        let keypress = |pressed| Event::Key { key: keycode, physical_key: None, pressed, repeat: false, modifiers: mods };
        frame(&mut app, vec![], vec![Event::ModifiersChanged(mods), keypress(true)]);
        frame(&mut app, vec![], vec![keypress(false)]);
        assert_eq!(app.sample_edits[&key].fade_in_ms > 0.0, faded);
        assert!(app.sample_edits[&key].reverse);
    }
    child.borrow_mut().close = true;
    assert!(frame(&mut app, vec![], vec![]).1, "focus main window on close");
    assert!(app.sample_edit_win.is_none() && app.se_geom.is_none());
    child.borrow_mut().close = false;
    open(&mut app);
    assert_eq!(count(&idle(&mut app)), 1);
    assert!(child.borrow().labels.is_empty());
    assert!(app.sample_edits[&key].reverse);
}
