// v1820 (card t_e5c172a4): the toolbar tables in docs/USAGE.md match the piano
// roll's toolbar. Rigs: v1750 (docked roll), v1120 (picker), v1770 (click).

/// `(name, key, shown by default)` for each row of USAGE's toolbar tables.
fn v1820_documented() -> Vec<(&'static str, Option<&'static str>, bool)> {
    let usage = include_str!("../../docs/USAGE.md");
    let (_, section) = usage.split_once("\n### Piano-roll toolbar\n").expect("toolbar section");
    let (section, _) = section.split_once("\n### ").expect("next section");
    let (shown, hidden) = section.split_once("\nHidden by default:\n").expect("second table");
    assert!(shown.contains("\nShown by default:\n"));
    let rows = |table: &'static str, visible: bool| {
        table.lines().filter(|l| l.starts_with("| **")).map(move |line| {
            let cells: Vec<_> = line.trim_matches('|').split('|').map(str::trim).collect();
            let [name, key, what] = cells[..] else { panic!("three cells: {line}") };
            assert!(!what.is_empty(), "{line}");
            let key = (key != "\u{2013}").then(|| key.trim_matches('`'));
            (name.trim_matches('*'), key, visible)
        })
    };
    rows(shown, true).chain(rows(hidden, false)).collect()
}

/// Every AccessKit node of `role` in the next frame.
fn v1820_nodes(
    app: &mut App, ctx: &egui::Context, role: egui::accesskit::Role,
) -> Vec<(egui::accesskit::NodeId, egui::accesskit::Node)> {
    let mut out = ctx.run_ui(egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
        time: Some(test_time()),
        ..Default::default()
    }, |ui| app.ui_root(ui));
    out.textures_delta.clear();
    let mut nodes = out.platform_output.accesskit_update.take().expect("accessibility enabled").nodes;
    nodes.retain(|(_, node)| node.role() == role);
    nodes
}

#[test]
fn v1820_usage_lists_every_roll_toolbar_button_with_its_key_and_default() {
    use egui::accesskit::{Role, Toggled};
    let (mut app, ctx) = v1750_docked_roll("v1820-usage");
    let docs = v1820_documented();

    // The right-click checklist is the full list of tools, with their defaults.
    let last = v1120_roll_icon(&mut app, &ctx, "Velocity curve").unwrap().0;
    let other: Vec<_> = v1820_nodes(&mut app, &ctx, Role::CheckBox).into_iter().map(|n| n.0).collect();
    let tail = v1120_row_tail(&app, last);
    v1120_open_roll_picker(&mut app, &ctx, tail);
    let mut list = v1820_nodes(&mut app, &ctx, Role::CheckBox);
    list.retain(|(id, _)| !other.contains(id));
    let top = |node: &egui::accesskit::Node| node.bounds().expect("checklist row").y0;
    list.sort_by(|a, b| top(&a.1).total_cmp(&top(&b.1)));
    let mut listed: Vec<_> = list.iter()
        .map(|(_, n)| (n.label().expect("tool name").to_owned(), n.toggled() == Some(Toggled::True)))
        .collect();
    // USAGE has one table per default; inside each, the order is the row's.
    listed.sort_by_key(|t| !t.1);
    let documented: Vec<_> = docs.iter().map(|d| (d.0.to_owned(), d.2)).collect();
    assert_eq!(documented, listed, "USAGE.md and the roll toolbar's checklist");

    // Show the hidden ones the way USAGE says: click them in the checklist.
    for (name, ..) in docs.iter().filter(|d| !d.2) {
        assert!(v1120_roll_icon(&mut app, &ctx, name).is_none(), "{name}: hidden until chosen");
        let entry = painted_text_rect(&ctx, &mut app, name).expect("checklist row");
        click_pt(&mut app, &ctx, entry.center());
        assert_eq!(app.status, format!("Roll toolbar: {name} shown"));
    }
    v377_press(&mut app, &ctx, egui::Key::Escape);
    frame(&mut app, &ctx, vec![]);

    // Each button shows the documented key and answers a click.
    let buttons = v1820_nodes(&mut app, &ctx, Role::Button);
    app.roll_clip = Some(vec![v386_note(72, 0, 100)]);
    for (name, key, _) in docs {
        let node = &buttons.iter().find(|(_, n)| n.label() == Some(name)).expect(name).1;
        assert_eq!(node.keyboard_shortcut(), key, "{name}: key");
        if name != "Redo note edit" {
            // Two selected notes of one pitch; the first crosses the start marker.
            let r = app.piano_roll.as_mut().unwrap();
            r.pat.notes = vec![v386_note(60, 0, 480), v386_note(60, 960, 480), v386_note(64, 480, 480)];
            r.sel_notes = vec![0, 1];
            r.start_tick = 240;
            r.changed = true;
            frame(&mut app, &ctx, vec![]);
        }
        app.status.clear();
        let status = v1770_click(&mut app, &ctx, name);
        assert!(!status.is_empty(), "{name}: the click answers");
    }
}
