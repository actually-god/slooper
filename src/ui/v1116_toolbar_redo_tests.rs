// v1116 (card t_554a0c41): the arranger toolbar's Redo icon rides the SAME
// `redo_project` seam as Ctrl+Shift+Z / Ctrl+Y / the settings slot. These pins
// drive the real strip through frame(): an accessible "Redo" button, its
// disabled state on an empty redo stack, a real click, the picker, and the
// roll's own stack.

fn v1116_app(tag: &str) -> (App, egui::Context) {
    let mut app = headless_app(tag);
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    clear_canvas(&mut app);
    // Opt-in like the sibling icons (hidden by default); the user enabled it.
    app.main_toolbar_visibility.insert("redo".into(), true);
    // frame_keys runs handle_shortcuts: it seeds the history base BEFORE the edit.
    frame_keys(&mut app, &ctx, vec![]);
    frame_keys(&mut app, &ctx, vec![]);
    for w in 0..win_count(&app) {
        set_visible(&mut app, w, false);
    }
    (app, ctx)
}

/// (bounds, disabled, painted-vector) of the accessible Redo button.
fn v1116_redo_icon(app: &mut App, ctx: &egui::Context) -> Option<(egui::Rect, bool, bool)> {
    let mut out = ctx.run_ui(egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
        time: Some(test_time()),
        ..Default::default()
    }, |ui| app.ui_root(ui));
    let tree = out.platform_output.accesskit_update.take().expect("accessibility enabled");
    let mut it = tree.nodes.iter().filter(|(_, n)| {
        n.role() == egui::accesskit::Role::Button && n.label() == Some("Redo")
    });
    let r = it.next().map(|(_, n)| {
        let b = n.bounds().expect("Redo bounds");
        let rect = egui::Rect::from_min_max(
            egui::pos2(b.x0 as f32, b.y0 as f32), egui::pos2(b.x1 as f32, b.y1 as f32),
        );
        let vector = out.shapes.iter().any(|cs| {
            matches!(&cs.shape, egui::epaint::Shape::LineSegment { points, .. }
                     if points.iter().all(|p| rect.contains(*p)))
        });
        (rect, n.is_disabled(), vector)
    });
    assert!(it.next().is_none(), "one accessible Redo button");
    out.textures_delta.clear();
    r
}

fn v1116_click(app: &mut App, ctx: &egui::Context, p: egui::Pos2, b: egui::PointerButton) {
    frame(app, ctx, vec![moved(p)]);
    frame(app, ctx, vec![moved(p), btn(p, b, true)]);
    frame(app, ctx, vec![btn(p, b, false)]);
}

/// One clip committed as ONE history step, then undone with the real key
/// combo: the redo stack holds that edit.
fn v1116_add_clip_then_undo(app: &mut App, ctx: &egui::Context) {
    let a = app.assets.len() as u32;
    app.assets.push(crate::assets::Asset::audio(
        a, "redo-test".into(), std::path::PathBuf::new(), vec![0.25; 96_000].into(), false,
    ));
    app.arr.insert(0, 0, Clip::new(a, 0));
    frame_keys(app, ctx, vec![]);
    frame_keys(app, ctx, vec![]);
    frame_keys(app, ctx, v650_cmd_z(false));
    assert_eq!(n_clips(app), 0, "fixture: the edit was undone: {}", app.status);
    assert_eq!(app.hist.redo_len(), 1, "fixture: one redo step");
}

#[test]
fn v1116_redo_icon_disabled_on_an_empty_stack_and_inert() {
    let (mut app, ctx) = v1116_app("v1116-empty");
    assert_eq!(app.hist.redo_len(), 0, "fixture: nothing to redo");
    let (r, disabled, vector) = v1116_redo_icon(&mut app, &ctx).expect("Redo icon enabled in the picker");
    assert!((r.width() - r.height()).abs() < 0.1 && vector, "square vector icon: {r:?}");
    assert!(disabled, "empty redo stack: the icon is unavailable");
    let status = app.status.clone();
    v1116_click(&mut app, &ctx, r.center(), egui::PointerButton::Primary);
    assert_eq!(app.status, status, "a disabled click does nothing: {}", app.status);
    assert_eq!(app.hist.redo_len(), 0);
}

#[test]
fn v1116_redo_icon_replays_the_latest_undone_edit() {
    let (mut app, ctx) = v1116_app("v1116-run");
    v1116_add_clip_then_undo(&mut app, &ctx);
    let (r, disabled, _) = v1116_redo_icon(&mut app, &ctx).expect("Redo icon");
    assert!(!disabled, "an undone edit is on the redo stack: available");
    v1116_click(&mut app, &ctx, r.center(), egui::PointerButton::Primary);
    assert_eq!(n_clips(&app), 1, "the click redid the edit: {}", app.status);
    assert!(app.status.starts_with("redo"), "same echo as the key: {}", app.status);
    assert_eq!(app.hist.redo_len(), 0);
    let (_, disabled, _) = v1116_redo_icon(&mut app, &ctx).expect("Redo icon");
    assert!(disabled, "redo stack drained: unavailable again");
}

#[test]
fn v1116_redo_icon_hover_names_the_live_binding() {
    let (mut app, ctx) = v1116_app("v1116-hover");
    // Rebind FIRST: a binding edit is a project edit and would fork the redo stack.
    app.short_keys[MidiAction::idx(MidiAction::Redo)] = Some(egui::Key::U);
    frame_keys(&mut app, &ctx, vec![]);
    v1116_add_clip_then_undo(&mut app, &ctx);
    let (r, _, _) = v1116_redo_icon(&mut app, &ctx).expect("Redo icon");
    let tips = hover_until_tip(&mut app, &ctx, r.center(), &["latest undone"]);
    assert!(tips.iter().any(|s| s.contains("key: Ctrl+U")), "live binding in hover: {tips:?}");
}

#[test]
fn v1116_redo_picker_hides_the_icon_but_not_the_command() {
    use egui::PointerButton::Primary;
    let (mut app, ctx) = v1116_app("v1116-picker");
    app.main_toolbar_visibility.remove("redo");
    v1116_add_clip_then_undo(&mut app, &ctx);
    assert!(v1116_redo_icon(&mut app, &ctx).is_none(), "Redo is opt-in");
    let tools = painted_text_rect(&ctx, &mut app, "Tools").expect("Tools button");
    v1116_click(&mut app, &ctx, tools.center(), Primary);
    frame(&mut app, &ctx, vec![]);
    let row = painted_text_rect(&ctx, &mut app, "Redo").expect("checklist row for Redo");
    v1116_click(&mut app, &ctx, row.center(), Primary);
    assert!(v1116_redo_icon(&mut app, &ctx).is_some(), "Redo shown");
    assert_eq!(app.status, "Toolbar: Redo shown");
    assert_eq!(app.hist.redo_len(), 1, "showing Redo does not replay the edit");

    let row = painted_text_rect(&ctx, &mut app, "Redo").expect("picker remains open");
    v1116_click(&mut app, &ctx, row.center(), Primary);
    assert!(v1116_redo_icon(&mut app, &ctx).is_none(), "Redo hidden");
    assert!(v1101_split_icon(&mut app, &ctx, 1440.0).is_some(), "Split visibility is independent");
    assert_eq!(n_clips(&app), 0, "the checkbox does not redo");
    assert_eq!(app.status, "Toolbar: Redo hidden");
    // The original key route is intact while the icon is hidden.
    frame_keys(&mut app, &ctx, v650_cmd_z(true));
    assert_eq!(n_clips(&app), 1, "Ctrl+Shift+Z still redoes while hidden: {}", app.status);
}

#[test]
fn v1116_redo_icon_never_steps_the_rolls_own_stack() {
    // A project redo step AND a roll with its own history: the icon is the
    // PROJECT command, so only the project stack moves.
    let (mut app, ctx) = v1116_app("v1116-roll");
    v1116_add_clip_then_undo(&mut app, &ctx);
    let mut roll = v166_roll_rig();
    roll.hist.commit(roll.pat.clone());
    roll.hist.commit(roll.pat.clone());
    roll.hist.undo();
    app.piano_roll = Some(Box::new(roll));
    for w in 0..win_count(&app) {
        set_visible(&mut app, w, false);
    }
    frame_keys(&mut app, &ctx, vec![]);
    let roll_redo = app.piano_roll.as_ref().unwrap().hist.redo_len();
    assert!(roll_redo >= 1 && app.hist.redo_len() >= 1, "fixture: both redo stacks populated");
    let (r, disabled, _) = v1116_redo_icon(&mut app, &ctx).expect("Redo icon");
    assert!(!disabled);
    v1116_click(&mut app, &ctx, r.center(), egui::PointerButton::Primary);
    assert_eq!(n_clips(&app), 1, "project edit redone: {}", app.status);
    assert_eq!(app.hist.redo_len(), 0);
    assert_eq!(app.piano_roll.as_ref().unwrap().hist.redo_len(), roll_redo,
               "the roll's own redo stack is untouched");
}
