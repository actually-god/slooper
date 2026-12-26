// v1490 (card t_d8d68e31): over-tall pop-up menus and submenus scroll.

const V1490_SMALL: [f32; 2] = [1000.0, 420.0];

/// One frame at `size`: every painted text with its rect and clip rect.
fn v1490_shot(
    app: &mut App,
    ctx: &egui::Context,
    size: [f32; 2],
    events: Vec<egui::Event>,
) -> Vec<(String, egui::Rect, egui::Rect)> {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size.into())),
        time: Some(test_time()),
        events,
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
    let texts = out
        .shapes
        .iter()
        .filter_map(|cs| match &cs.shape {
            egui::epaint::Shape::Text(t) => Some((
                t.galley.text().to_owned(),
                egui::Rect::from_min_size(t.pos, t.galley.rect.size()),
                cs.clip_rect,
            )),
            _ => None,
        })
        .collect();
    out.textures_delta.clear();
    texts
}

/// Center of the topmost visible text equal to `want`.
fn v1490_at(app: &mut App, ctx: &egui::Context, want: &str) -> Option<egui::Pos2> {
    v1490_shot(app, ctx, V1490_SMALL, vec![])
        .iter()
        .rev()
        .find(|(t, r, c)| t == want && c.contains(r.center()))
        .map(|(_, r, _)| r.center())
}

fn v1490_click(app: &mut App, ctx: &egui::Context, p: egui::Pos2, b: egui::PointerButton) {
    v1490_shot(app, ctx, V1490_SMALL, vec![moved(p)]);
    v1490_shot(app, ctx, V1490_SMALL, vec![btn(p, b, true)]);
    v1490_shot(app, ctx, V1490_SMALL, vec![btn(p, b, false)]);
    for _ in 0..3 {
        v1490_shot(app, ctx, V1490_SMALL, vec![]);
    }
}

fn v1490_wheel(app: &mut App, ctx: &egui::Context, p: egui::Pos2, dy: f32) {
    v1490_shot(
        app,
        ctx,
        V1490_SMALL,
        vec![
            moved(p),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, dy),
                modifiers: Default::default(),
                phase: egui::TouchPhase::Move,
            },
        ],
    );
    for _ in 0..30 {
        v1490_shot(app, ctx, V1490_SMALL, vec![]);
    }
}

/// Middle of the scrollbar lane of the pop-up under `p`.
fn v1490_bar(ctx: &egui::Context, p: egui::Pos2, y: f32) -> (egui::Rect, egui::Pos2) {
    let layer = ctx.layer_id_at(p).expect("pop-up layer");
    let rect = ctx.memory(|m| m.area_rect(layer.id)).expect("pop-up rect");
    let edge = egui::Frame::menu(&ctx.global_style()).total_margin().right;
    (rect, egui::pos2(rect.right() - edge - crate::kit::SCROLLBAR_W * 0.5, y))
}

/// Right-click `row`, open "move to", then drive the 120-folder submenu:
/// on screen, scrollbar click keeps it open, wheel reaches the last folder,
/// and that folder is clickable.
fn v1490_drive(tag: &str, project_row: bool) {
    let mut app = headless_app(tag);
    let root = std::env::temp_dir().join(format!("sp-uity-{tag}/samples"));
    let _ = std::fs::remove_dir_all(&root);
    for i in 0..120 {
        std::fs::create_dir_all(root.join(format!("f{i:03}"))).unwrap();
        v28_wav(&root, &format!("f{i:03}/x.wav"));
    }
    let dir = if project_row {
        root.parent().unwrap().join("elsewhere")
    } else {
        root.clone()
    };
    v28_wav(&dir, "hat.wav");
    app.rack[0].path = root.display().to_string();
    app.rack_rescan(0);
    let ctx = egui::Context::default();
    frame(&mut app, &ctx, vec![]);
    app.ensure_asset(&dir.join("hat.wav")).unwrap();
    for _ in 0..3 {
        v1490_shot(&mut app, &ctx, V1490_SMALL, vec![]);
    }
    // Scroll the rack until the file row shows.
    let mut row = v1490_at(&mut app, &ctx, "hat");
    for _ in 0..40 {
        if row.is_some() {
            break;
        }
        v1490_wheel(&mut app, &ctx, egui::pos2(80.0, 250.0), -400.0);
        row = v1490_at(&mut app, &ctx, "hat");
    }
    v1490_click(&mut app, &ctx, row.expect("file row"), egui::PointerButton::Secondary);
    let mt = v1490_at(&mut app, &ctx, "move to").expect("move to row");
    v1490_click(&mut app, &ctx, mt, egui::PointerButton::Primary);

    let top = if project_row { "(primary root)" } else { "(folder root)" };
    let texts = v1490_shot(&mut app, &ctx, V1490_SMALL, vec![]);
    let (_, head, clip) = texts
        .iter()
        .find(|(t, ..)| t == top)
        .expect("submenu open")
        .clone();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, V1490_SMALL.into());
    assert!(screen.contains_rect(head), "submenu starts on screen: {head:?}");
    assert!(clip.bottom() <= screen.bottom() + 0.5, "submenu viewport on screen: {clip:?}");
    assert!(v1490_at(&mut app, &ctx, "f119").is_none(), "last folder starts off view");

    // A click on the scrollbar (egui's default closes a menu on any click).
    let (menu, bar) = v1490_bar(&ctx, head.center(), clip.center().y);
    assert!(screen.expand(0.5).contains_rect(menu), "submenu on screen: {menu:?}");
    v1490_click(&mut app, &ctx, bar, egui::PointerButton::Primary);
    let texts = v1490_shot(&mut app, &ctx, V1490_SMALL, vec![]);
    assert!(texts.iter().any(|(t, ..)| t == "(folder root)" || t == "(primary root)")
        || texts.iter().any(|(t, ..)| t.starts_with('f') && t.len() == 4),
        "scrollbar click keeps the submenu open");
    assert!(texts.iter().any(|(t, ..)| t == "move to"), "and its parent menu");

    let inside = egui::pos2(head.center().x, clip.center().y);
    for _ in 0..30 {
        if v1490_at(&mut app, &ctx, "f119").is_some() {
            break;
        }
        v1490_wheel(&mut app, &ctx, inside, -300.0);
    }
    let last = v1490_at(&mut app, &ctx, "f119").expect("wheel reaches the last folder");
    assert!(screen.contains(last));
    v1490_click(&mut app, &ctx, last, egui::PointerButton::Primary);
    assert!(root.join("f119/hat.wav").exists(), "last entry clicked: file moved");
}

#[test]
fn v1490_rack_file_move_to_scrolls_and_last_entry_clicks() {
    v1490_drive("v1490file", false);
}

#[test]
fn v1490_project_asset_move_to_scrolls_and_last_entry_clicks() {
    v1490_drive("v1490proj", true);
}

/// A bare click menu (egui closes it on any click), wrapped or not.
fn v1490_bare(
    ctx: &egui::Context,
    rows: usize,
    wrap: bool,
    events: Vec<egui::Event>,
) -> Option<(egui::Rect, egui::Rect)> {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(500.0, 300.0))),
        time: Some(test_time()),
        events,
        ..Default::default()
    };
    let mut seen = None;
    let mut out = ctx.run_ui(raw, |ui| {
        let anchor = ui.button("anchor");
        let body = |ui: &mut egui::Ui| {
            for i in 0..rows {
                let _ = ui.button(format!("row {i}"));
            }
            ui.clip_rect()
        };
        let menu = egui::Popup::menu(&anchor).open(true);
        let shown = if wrap {
            menu.show(crate::kit::scrolled(body))
        } else {
            menu.show(body)
        };
        seen = shown.map(|r| (r.response.rect, r.inner));
    });
    out.textures_delta.clear();
    seen
}

#[test]
fn v1490_short_menu_keeps_its_size() {
    for rows in [1, 5] {
        let (plain, wrapped) = (egui::Context::default(), egui::Context::default());
        let (mut a, mut b) = (None, None);
        for _ in 0..4 {
            a = v1490_bare(&plain, rows, false, vec![]);
            b = v1490_bare(&wrapped, rows, true, vec![]);
        }
        let (a, b) = (a.unwrap().0, b.unwrap().0);
        // ScrollArea rounds its view to whole points; a gutter would add 10.
        assert!((a.size() - b.size()).abs().max_elem() < 1.0, "{rows} rows: {a:?} vs {b:?}");
    }
}

#[test]
fn v1490_scrollbar_click_keeps_a_click_menu_open() {
    let ctx = egui::Context::default();
    let mut open = true;
    let mut step = |events: Vec<egui::Event>| {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(500.0, 300.0))),
            time: Some(test_time()),
            events,
            ..Default::default()
        };
        let mut menu = egui::Rect::NOTHING;
        let mut out = ctx.run_ui(raw, |ui| {
            let anchor = ui.button("anchor");
            let shown = egui::Popup::menu(&anchor)
                .open_bool(&mut open)
                .show(crate::kit::scrolled(|ui: &mut egui::Ui| {
                    for i in 0..100 {
                        let _ = ui.button(format!("row {i}"));
                    }
                }));
            if let Some(r) = shown {
                menu = r.response.rect;
            }
        });
        out.textures_delta.clear();
        (open, menu)
    };
    let mut menu = egui::Rect::NOTHING;
    for _ in 0..4 {
        menu = step(vec![]).1;
    }
    assert!(menu.top() >= 0.0 && menu.bottom() <= 300.0, "capped to the window: {menu:?}");
    let edge = egui::Frame::menu(&ctx.global_style()).total_margin().right;
    let bar = egui::pos2(menu.right() - edge - crate::kit::SCROLLBAR_W * 0.5, menu.center().y);
    step(vec![moved(bar)]);
    step(vec![btn(bar, egui::PointerButton::Primary, true)]);
    assert!(step(vec![btn(bar, egui::PointerButton::Primary, false)]).0, "bar click keeps it open");
    assert!(step(vec![]).0);
    // A click on the rows still closes it, as before.
    let row = egui::pos2(menu.left() + 14.0, menu.center().y);
    step(vec![moved(row)]);
    step(vec![btn(row, egui::PointerButton::Primary, true)]);
    assert!(!step(vec![btn(row, egui::PointerButton::Primary, false)]).0, "row click closes");
}

#[test]
fn v1490_every_menu_site_scrolls() {
    fn walk(dir: &std::path::Path, files: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                walk(&p, files);
            } else if p.extension().is_some_and(|x| x == "rs")
                && !p.to_string_lossy().contains("test")
            {
                files.push(p);
            }
        }
    }
    let mut files = Vec::new();
    walk(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut files);
    let mut sites = 0usize;
    for f in files {
        let src = std::fs::read_to_string(&f).unwrap().replace('\r', "");
        let prod = src.split("\nmod tests {").next().unwrap();
        let code: String = prod
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        for needle in [".context_menu(", ".menu_button(", "Popup::menu(", "Popup::new("] {
            for (at, _) in code.match_indices(needle) {
                // coverage_audit.rs names the needle inside a string literal.
                if code[..at].ends_with('"') {
                    continue;
                }
                let rest = &code[at + needle.len()..];
                let rest = match needle.starts_with("Popup") {
                    true => &rest[rest.find(".show(").expect("popup is shown")..],
                    false => rest,
                };
                let end = (0..=rest.len().min(160)).rev().find(|i| rest.is_char_boundary(*i)).unwrap();
                assert!(
                    rest[..end].contains("kit::scrolled("),
                    "{}: menu body not wrapped in kit::scrolled: {}",
                    f.display(),
                    &code[at..code.len().min(at + 60)]
                );
                sites += 1;
            }
        }
    }
    assert_eq!(sites, 34, "scan went blind: {sites}");
}
