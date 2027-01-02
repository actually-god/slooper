// v1283 (card t_76849456): renaming a track from the arranger header: the
// track menu's "Rename…", a double-click on the name, Enter / Esc / empty,
// shortcut isolation, truncation with the full name on hover, and Undo.

fn v1283_app(tag: &str) -> (App, egui::Context) {
    let mut app = headless_app(tag);
    let ctx = egui::Context::default();
    for _ in 0..3 {
        frame_keys(&mut app, &ctx, vec![]);
    }
    (app, ctx)
}

fn v1283_idle(app: &mut App, ctx: &egui::Context, n: usize) {
    for _ in 0..n {
        frame_keys(app, ctx, vec![]);
    }
}

fn v1283_click(app: &mut App, ctx: &egui::Context, p: egui::Pos2, b: egui::PointerButton) {
    frame_keys(app, ctx, vec![moved(p), btn(p, b, true)]);
    frame_keys(app, ctx, vec![moved(p), btn(p, b, false)]);
}

/// The name button: the head of track `t`'s arranger strip.
fn v1283_head(app: &App, t: usize) -> egui::Pos2 {
    let strip = app
        .mix_strip_rects
        .iter()
        .find(|(i, _)| *i == t)
        .expect("strip visible")
        .1;
    strip.min + egui::vec2(MIX_STRIP_NAME_W * 0.5, 7.0)
}

fn v1283_double(app: &mut App, ctx: &egui::Context, p: egui::Pos2) {
    v1283_idle(app, ctx, 30);
    v1283_click(app, ctx, p, egui::PointerButton::Primary);
    v1283_click(app, ctx, p, egui::PointerButton::Primary);
    v1283_idle(app, ctx, 3);
}

fn v1283_key(app: &mut App, ctx: &egui::Context, key: egui::Key, m: egui::Modifiers) {
    frame_keys(app, ctx, vec![key_ev(key, m)]);
    frame_keys(app, ctx, vec![key_up(key, m)]);
    v1283_idle(app, ctx, 2);
}

fn v1283_type(app: &mut App, ctx: &egui::Context, text: &str) {
    frame_keys(app, ctx, vec![egui::Event::Text(text.to_string())]);
    v1283_idle(app, ctx, 1);
}

fn v1283_clear_field(app: &mut App, ctx: &egui::Context) {
    let cmd = egui::Modifiers { command: true, ctrl: true, ..Default::default() };
    v1283_key(app, ctx, egui::Key::A, cmd);
    v1283_key(app, ctx, egui::Key::Backspace, Default::default());
}

/// Every text shape of one frame, flattened, as (position, painted glyphs).
fn v1283_texts(shape: &egui::epaint::Shape, out: &mut Vec<(egui::Pos2, String)>) {
    match shape {
        egui::epaint::Shape::Text(t) => {
            let glyphs = t.galley.rows.iter().flat_map(|r| r.glyphs.iter());
            out.push((t.pos, glyphs.map(|g| g.chr).collect()));
        }
        egui::epaint::Shape::Vec(v) => v.iter().for_each(|s| v1283_texts(s, out)),
        _ => {}
    }
}

fn v1283_painted(app: &mut App, ctx: &egui::Context) -> Vec<(egui::Pos2, String)> {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
        time: Some(test_time()),
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
    out.textures_delta.clear();
    let mut texts = Vec::new();
    for c in &out.shapes {
        v1283_texts(&c.shape, &mut texts);
    }
    texts
}

/// The text painted inside track `t`'s name cell.
fn v1283_header_text(app: &mut App, ctx: &egui::Context, t: usize) -> String {
    let p = v1283_head(app, t);
    let cell = egui::Rect::from_center_size(p, egui::vec2(MIX_STRIP_NAME_W, 14.0));
    let hits: Vec<String> = v1283_painted(app, ctx)
        .into_iter()
        .filter(|(at, _)| cell.contains(*at + egui::vec2(1.0, 6.0)))
        .map(|(_, s)| s)
        .collect();
    assert_eq!(hits.len(), 1, "one label in the name cell: {hits:?}");
    hits[0].clone()
}

#[test]
fn v1283_menu_rename_commits_on_enter_and_is_undoable() {
    let (mut app, ctx) = v1283_app("v1283menu");
    let p = v1283_head(&app, 1);
    v1283_click(&mut app, &ctx, p, egui::PointerButton::Secondary);
    v1283_idle(&mut app, &ctx, 3);
    let item = galley_at(&mut app, &ctx, "Rename\u{2026}").expect("menu item").center();
    v1283_click(&mut app, &ctx, item, egui::PointerButton::Primary);
    v1283_idle(&mut app, &ctx, 3);
    assert!(app.track_rename.is_some(), "dialog open: {}", app.status);
    assert!(ctx.text_edit_focused(), "field holds the keyboard");

    v1283_type(&mut app, &ctx, "Bass");
    v1283_key(&mut app, &ctx, egui::Key::Enter, Default::default());
    assert!(app.track_rename.is_none(), "closed on Enter");
    assert_eq!(app.arr.tracks[1].name.as_deref(), Some("Bass"));
    assert!(app.status.contains("Bass"), "echo: {}", app.status);
    assert_eq!(v1283_header_text(&mut app, &ctx, 1), "Bass");
    assert_eq!(v1283_header_text(&mut app, &ctx, 0), "Track 1", "neighbour");

    let cmd = egui::Modifiers { command: true, ctrl: true, ..Default::default() };
    v1283_key(&mut app, &ctx, egui::Key::Z, cmd);
    assert_eq!(app.arr.tracks[1].name, None, "Ctrl+Z: {}", app.status);
    assert_eq!(v1283_header_text(&mut app, &ctx, 1), "Track 2");
}

#[test]
fn v1283_double_click_esc_cancels_and_empty_restores() {
    let (mut app, ctx) = v1283_app("v1283dbl");
    app.arr.set_track_name(0, "Drums");
    v1283_idle(&mut app, &ctx, 2);

    // One click selects and renames nothing.
    let p = v1283_head(&app, 0);
    v1283_click(&mut app, &ctx, p, egui::PointerButton::Primary);
    v1283_idle(&mut app, &ctx, 3);
    assert!(app.track_rename.is_none(), "single click");

    v1283_double(&mut app, &ctx, p);
    assert_eq!(app.track_rename.as_ref().map(|d| d.1.as_str()), Some("Drums"));
    v1283_type(&mut app, &ctx, "XYZ");
    v1283_key(&mut app, &ctx, egui::Key::Escape, Default::default());
    assert!(app.track_rename.is_none(), "Esc closes");
    assert_eq!(app.arr.tracks[0].name.as_deref(), Some("Drums"), "Esc keeps the name");
    assert!(app.status.contains("cancelled"), "echo: {}", app.status);

    v1283_double(&mut app, &ctx, p);
    v1283_clear_field(&mut app, &ctx);
    v1283_key(&mut app, &ctx, egui::Key::Enter, Default::default());
    assert_eq!(app.arr.tracks[0].name, None, "empty restores: {}", app.status);
    assert_eq!(v1283_header_text(&mut app, &ctx, 0), "Track 1");
}

#[test]
fn v1283_typing_does_not_reach_app_shortcuts() {
    let (mut app, ctx) = v1283_app("v1283keys");
    let p = v1283_head(&app, 0);
    v1283_double(&mut app, &ctx, p);
    assert!(app.track_rename.is_some(), "dialog open");
    assert!(app.key_modal_open(), "keyboard-modal");
    let playing = app.backend.engine.transport_on();
    let keys: Vec<egui::Key> = app.short_keys.iter().flatten().map(|b| b.key).collect();
    assert!(keys.contains(&egui::Key::Space), "Space is bound: {keys:?}");
    for k in [egui::Key::Space, egui::Key::Delete, egui::Key::M, egui::Key::R] {
        v1283_key(&mut app, &ctx, k, Default::default());
    }
    assert_eq!(app.backend.engine.transport_on(), playing, "Space stayed text");
    assert!(app.track_rename.is_some(), "still typing");

    // With the field unfocused the dialog is still modal for the keyboard.
    let blank = egui::pos2(900.0, 500.0);
    v1283_idle(&mut app, &ctx, 30);
    v1283_click(&mut app, &ctx, blank, egui::PointerButton::Primary);
    v1283_idle(&mut app, &ctx, 3);
    v1283_key(&mut app, &ctx, egui::Key::Space, Default::default());
    assert_eq!(app.backend.engine.transport_on(), playing, "modal without focus");
}

#[test]
fn v1283_long_name_truncates_with_the_full_name_on_hover() {
    let (mut app, ctx) = v1283_app("v1283long");
    // The default labels still paint whole, two digits included.
    let visible: Vec<usize> = app
        .mix_strip_rects
        .iter()
        .filter(|(_, r)| app.mix_geom.mixer_view.contains_rect(*r))
        .map(|(t, _)| *t)
        .collect();
    assert!(!visible.is_empty());
    for t in visible {
        assert_eq!(v1283_header_text(&mut app, &ctx, t), format!("Track {}", t + 1));
    }
    let full = "Lead Vocal double take";
    app.arr.set_track_name(0, full);
    app.trk_color[0] = Some(0);
    v1283_idle(&mut app, &ctx, 2);
    let left = v1283_head(&app, 0).x - MIX_STRIP_NAME_W * 0.5;
    let (at, _) = v1283_painted(&mut app, &ctx)
        .into_iter()
        .find(|(_, s)| s.starts_with("Lead"))
        .expect("name painted");
    assert!(at.x >= left + 0.5 + MIX_STRIP_CHIP_W, "name clear of the colour chip: {at:?}");
    let shown = v1283_header_text(&mut app, &ctx, 0);
    assert!(shown.ends_with('\u{2026}'), "cut: {shown:?}");
    assert!(full.starts_with(shown.trim_end_matches('\u{2026}').trim_end()), "{shown:?}");

    let p = v1283_head(&app, 0);
    frame_keys(&mut app, &ctx, vec![moved(p)]);
    v1283_idle(&mut app, &ctx, 90);
    let tip = v1283_painted(&mut app, &ctx);
    assert!(tip.iter().any(|(_, s)| s.starts_with(full)), "full name on hover: {tip:?}");
}

// Use eframe's immediate-renderer seam to give the real dialog independent
// input after a title drop. A second copy on either surface is a failure.
#[test]
fn v3860_track_rename_outside_edit_cancel_focus_and_reopen() {
    use egui::{Event, Key, PointerButton::Primary, Pos2, Rect, ViewportId, pos2, vec2};
    use std::{cell::RefCell, rc::Rc};

    #[derive(Default)]
    struct Child {
        id: Option<ViewportId>,
        events: Vec<Event>,
        close: bool,
        apply: Option<Pos2>,
    }
    let (mut app, ctx) = v1283_app("v3860");
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    ctx.set_embed_viewports(false);
    let child = Rc::new(RefCell::new(Child::default()));
    let display = child.clone();
    egui::Context::set_immediate_viewport_renderer(move |ctx, mut vp| {
        let mut c = display.borrow_mut();
        assert_eq!(vp.ids.parent, ViewportId::ROOT);
        assert_ne!(vp.ids.this, ViewportId::ROOT);
        assert_eq!(*c.id.get_or_insert(vp.ids.this), vp.ids.this);
        assert_eq!(vp.builder.title.as_deref(), Some("Rename track"));
        assert!(vp.builder.position.unwrap().x > 1620.0, "outside root in desktop points");
        let size = vp.builder.inner_size.unwrap();
        let mut input = egui::RawInput {
            viewport_id: vp.ids.this,
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            events: std::mem::take(&mut c.events), time: Some(test_time()), ..Default::default()
        };
        let info = input.viewports.entry(vp.ids.this).or_default();
        info.parent = Some(vp.ids.parent);
        if std::mem::take(&mut c.close) { info.events.push(egui::ViewportEvent::Close); }
        let mut out = ctx.run_ui(input, |ui| (vp.viewport_ui_cb)(ui));
        out.textures_delta.clear();
        let mut buttons = out.shapes.iter().filter_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text() == "Apply" => {
                let p = galley_marker(t).center();
                s.clip_rect.contains(p).then_some(p)
            }
            _ => None,
        });
        c.apply = buttons.next();
        assert!(buttons.next().is_none());
    });
    let frame = |app: &mut App, events: Vec<Event>, keys: Vec<Event>| {
        child.borrow_mut().apply = None;
        child.borrow_mut().events = keys;
        let size = vec2(1440.0, 853.0);
        let mut raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            events, time: Some(test_time()), ..Default::default()
        };
        raw.viewports.entry(ViewportId::ROOT).or_default().inner_rect =
            Some(Rect::from_min_size(pos2(180.0, 60.0), size));
        let mut out = ctx.run_ui(raw, |ui| { app.handle_shortcuts(ui.ctx()); app.ui_root(ui); });
        out.textures_delta.clear();
        let embedded = out.shapes.iter().any(|s| matches!(&s.shape,
            egui::Shape::Text(t) if t.galley.text() == "Rename track"));
        let focus = out.viewport_output[&ViewportId::ROOT].commands.contains(&egui::ViewportCommand::Focus);
        (embedded, focus)
    };
    for (action, suffix, expected) in [
        ("Enter", "ss", "Bass"),
        ("Escape", "d", "Bass"),
        ("Close", "d", "Bass"),
        ("Apply", "njo", "Banjo"),
    ] {
        let head = v1283_head(&app, 0);
        v1283_double(&mut app, &ctx, head);
        if action != "Enter" {
            assert_eq!(app.track_rename.as_ref().unwrap().1, "Bass");
            v1283_clear_field(&mut app, &ctx);
        }
        v1283_type(&mut app, &ctx, "Ba");
        let title = galley_at_last(&mut app, &ctx, "Rename track").unwrap().center();
        assert!(child.borrow().apply.is_none());
        let drop = pos2(1820.0, 250.0);
        frame(&mut app, vec![moved(title), btn(title, Primary, true)], vec![]);
        frame(&mut app, vec![moved(drop)], vec![]);
        frame(&mut app, vec![btn(drop, Primary, false)], vec![]);
        let (embedded, _) = frame(&mut app, vec![], vec![]);
        assert!(!embedded && child.borrow().apply.is_some(), "expected one external dialog");
        frame(&mut app, vec![], vec![Event::Text(suffix.into())]);
        assert_eq!(app.track_rename.as_ref().unwrap().1, format!("Ba{suffix}"));
        let events = match action {
            "Enter" => vec![key_ev(Key::Enter, Default::default())],
            "Escape" => vec![key_ev(Key::Escape, Default::default())],
            "Close" => { child.borrow_mut().close = true; vec![] }
            _ => {
                let p = child.borrow().apply.unwrap();
                frame(&mut app, vec![], vec![moved(p), btn(p, Primary, true)]);
                vec![btn(p, Primary, false)]
            }
        };
        assert!(frame(&mut app, vec![], events).1, "{action}: return focus to root");
        assert!(app.track_rename.is_none());
        assert_eq!(app.arr.tracks[0].name.as_deref(), Some(expected), "{action}");
        assert!(!frame(&mut app, vec![], vec![]).0 && child.borrow().apply.is_none());
    }
}
