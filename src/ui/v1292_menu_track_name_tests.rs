// v1292 (card t_d47c96e3): the track name in the clip menu's "Move to track"
// list, the track templates window, the Export scope, the child-track removal
// question and the default take name. Unnamed tracks read as before.

const V1292_LONG: &str = "Lead vocal double tracked through the old ribbon mic";

/// Every painted text at the 853 viewport: (shown string, position, width).
fn v1292_texts(app: &mut App, ctx: &egui::Context) -> Vec<(String, egui::Pos2, f32)> {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
        time: Some(test_time()),
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
    let texts = out
        .shapes
        .iter()
        .filter_map(|cs| match &cs.shape {
            egui::epaint::Shape::Text(t) => {
                let shown = t.galley.rows.iter().flat_map(|r| r.row.glyphs.iter().map(|g| g.chr));
                Some((shown.collect(), t.pos, t.galley.size().x))
            }
            _ => None,
        })
        .collect();
    out.textures_delta.clear();
    texts
}

/// The first text starting with `head` that is painted cut.
fn v1292_cut(texts: &[(String, egui::Pos2, f32)], head: &str) -> (String, egui::Pos2, f32) {
    let mut cut = texts
        .iter()
        .filter(|(s, _, _)| s.starts_with(head) && s.contains('\u{2026}'));
    cut.next()
        .unwrap_or_else(|| panic!("no cut {head:?} in {texts:?}"))
        .clone()
}

fn v1292_has(texts: &[(String, egui::Pos2, f32)], want: &str) -> bool {
    texts.iter().any(|(s, _, _)| s == want)
}

fn v1292_open_move_to(app: &mut App, ctx: &egui::Context) -> egui::Pos2 {
    clear_canvas(app);
    frame(app, ctx, vec![]);
    let kick = app.rack[0].files[0].path.clone();
    let a = app.ensure_asset(std::path::Path::new(&kick)).unwrap() as u32;
    app.arr.insert(0, 0, Clip::new(a, 0));
    frame(app, ctx, vec![]);
    let top0 = app.grid_anchor - app.vscroll;
    let p = egui::pos2(250.0, top0 + app.track_h(0) * 0.5);
    click_pt(app, ctx, p);
    rmb(app, ctx, p);
    let mv = galley_at_last(app, ctx, "Move to track").expect("clip menu").center();
    click_pt(app, ctx, mv);
    frame(app, ctx, vec![]);
    mv
}

/// The texts inside the track list: right of the menu entry, left of the
/// mixer (the arranger header and mixer paint names of their own).
fn v1292_list(app: &mut App, ctx: &egui::Context, mv: egui::Pos2) -> Vec<(String, egui::Pos2, f32)> {
    let mut texts = v1292_texts(app, ctx);
    texts.retain(|(_, p, _)| p.x > mv.x && p.x < 1000.0);
    texts
}

#[test]
fn v1292_move_to_track_lists_names_and_spells_out_a_cut_one() {
    let mut app = headless_app("v1292move");
    let ctx = egui::Context::default();
    app.arr.set_track_name(1, "Bass");
    app.arr.set_track_name(2, V1292_LONG);
    let mv = v1292_open_move_to(&mut app, &ctx);

    let texts = v1292_list(&mut app, &ctx, mv);
    assert!(v1292_has(&texts, "Bass"), "named: {texts:?}");
    assert!(v1292_has(&texts, "Track 4"), "unnamed keeps its number: {texts:?}");
    assert!(!v1292_has(&texts, V1292_LONG), "the row is cut: {texts:?}");
    let (shown, pos, width) = v1292_cut(&texts, "Lead vocal");
    assert!(width <= crate::kit::TRACK_MENU_NAME_W, "{shown:?} is {width} wide");

    // Hovering the row opens its lanes, headed by the whole (wrapped) name.
    frame(&mut app, &ctx, vec![moved(pos + egui::vec2(8.0, 6.0))]);
    for _ in 0..20 {
        frame(&mut app, &ctx, vec![]);
    }
    let texts = v1292_list(&mut app, &ctx, mv);
    assert!(v1292_has(&texts, "lane 1 (parent)"), "submenu: {texts:?}");
    let want = V1292_LONG.replace(' ', "");
    let full = texts.iter().find(|(s, _, _)| s.replace(' ', "") == want);
    let width = full.unwrap_or_else(|| panic!("full name: {texts:?}")).2;
    assert!(width <= crate::kit::TRACK_MENU_NAME_W, "wrapped, not widened: {width}");
}

/// Right-clicks the mixer's "Track 1" head, names the track while the menu is
/// open, then picks "Track templates".
fn v1292_open_templates(app: &mut App, ctx: &egui::Context, name: &str) {
    clear_canvas(app);
    app.show_master = false;
    for _ in 0..3 {
        frame(app, ctx, vec![]);
    }
    let head = galley_centers(app, ctx, "Track 1", false)
        .into_iter()
        .find(|c| c.x > 1000.0 && c.y < 853.0)
        .expect("mixer head");
    rmb(app, ctx, head);
    app.arr.set_track_name(0, name);
    let item = galley_at_last(app, ctx, "Track templates").expect("menu entry");
    click_pt(app, ctx, item.center());
    frame(app, ctx, vec![]);
}

#[test]
fn v1292_templates_window_takes_the_name() {
    let mut app = headless_app("v1292tplsym");
    let ctx = egui::Context::default();
    // A name with no file-safe character would make "save" refuse.
    v1292_open_templates(&mut app, &ctx, "\u{266a}\u{266a}");
    assert_eq!(app.tpl_name, "Track 1");

    let mut app = headless_app("v1292tpl");
    let ctx = egui::Context::default();
    v1292_open_templates(&mut app, &ctx, "Kick");
    assert_eq!(app.tpl_name, "Kick", "the save box is prefilled with the name");
    let texts = v1292_texts(&mut app, &ctx);
    assert!(
        texts.iter().any(|(s, _, _)| s.starts_with("Kick - a template keeps")),
        "footnote names the track: {texts:?}"
    );

    app.arr.set_track_name(0, V1292_LONG);
    let texts = v1292_texts(&mut app, &ctx);
    assert!(
        texts.iter().any(|(s, _, _)| s.contains("\u{2026} - a template keeps")),
        "footnote carries the cut name: {texts:?}"
    );
}

#[test]
fn v1292_export_scope_and_removal_question_name_the_track() {
    let mut app = headless_app("v1292export");
    let ctx = egui::Context::default();
    let scope = |app: &mut App, ctx: &egui::Context| {
        app.show_export = true;
        for _ in 0..3 {
            frame(app, ctx, vec![]);
        }
        v1292_texts(app, ctx)
    };
    let texts = scope(&mut app, &ctx);
    assert!(v1292_has(&texts, "Track 1 (selected)"), "{texts:?}");
    app.arr.set_track_name(0, "Kick");
    let texts = scope(&mut app, &ctx);
    assert!(v1292_has(&texts, "Kick (selected)"), "{texts:?}");
    app.arr.set_track_name(0, V1292_LONG);
    let texts = scope(&mut app, &ctx);
    let cut = |s: &str| s.starts_with("Lead vocal") && s.ends_with("\u{2026} (selected)");
    assert!(texts.iter().any(|(s, _, _)| cut(s)), "cut scope label: {texts:?}");

    app.show_export = false;
    app.arr.set_track_name(0, "Kick");
    let kick = app.rack[0].files[0].path.clone();
    let a = app.ensure_asset(std::path::Path::new(&kick)).unwrap() as u32;
    app.arr.add_lane(0);
    app.arr.insert(0, 1, Clip::new(a, 0));
    app.request_lane_removal(0);
    let body = app.pending_confirm.as_ref().expect("asks first").ask.body.clone();
    assert!(body.starts_with("The last child track of Kick holds 1 clip."), "{body}");
}

#[test]
fn v1292_take_names_use_the_track_name_and_stay_file_safe() {
    assert_eq!(take_asset_name("Set", Some("M2"), "Kick"), "Set-M2-Kick");
    assert_eq!(take_asset_name("", None, "AC/DC: live?"), "AC-DC- live");
    assert_eq!(take_asset_name("", None, "Aux"), "take-Aux");
    assert_eq!(take_asset_name("", None, "com3.wet"), "take-com3.wet");
    assert_eq!(take_asset_name("", None, "?"), "take");
    assert_eq!(take_asset_name("Set", None, "Aux"), "Set-Aux");
    let long = take_asset_name("", None, &"\u{e9}".repeat(64));
    assert_eq!(long.chars().count(), 32, "the file name stays short");

    // The recording path itself reads the track's label.
    let mut app = headless_app("v1292take");
    // Not "Kick": the fixture holds kick.wav, and a case-insensitive file
    // system would number the take "Kick-2".
    app.arr.set_track_name(0, "Vox");
    app.proj_name.clear();
    let data: std::sync::Arc<[f32]> = vec![0.0f32; 2048].into();
    app.take_pipeline(0, 0, data, false, None);
    let names: Vec<String> = app.assets.iter().map(|a| a.name.clone()).collect();
    assert!(names.iter().any(|n| n == "Vox"), "{names:?}");
}
