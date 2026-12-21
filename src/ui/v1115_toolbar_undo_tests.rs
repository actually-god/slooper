// v1115 (card t_f61f0c8f): the arranger toolbar's Undo icon rides the SAME
// `undo_project` seam as Ctrl+Z / the settings slot. These pins drive the real
// strip through frame(): an accessible "Undo" button, its disabled state, a real
// click, the picker, and the roll's own stack.

fn v1115_app(tag: &str) -> (App, egui::Context) {
    let mut app = headless_app(tag);
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    // Opt-in icon (default hidden keeps the minimal-theme census ledger
    // unchanged): the user turns it on in the Tools checklist.
    app.main_toolbar_visibility.insert("undo".to_owned(), true);
    clear_canvas(&mut app);
    // frame_keys runs handle_shortcuts: it seeds the history base BEFORE the edit.
    frame_keys(&mut app, &ctx, vec![]);
    frame_keys(&mut app, &ctx, vec![]);
    for w in 0..win_count(&app) {
        set_visible(&mut app, w, false);
    }
    (app, ctx)
}

/// (bounds, disabled, painted-vector) of the accessible Undo button.
fn v1115_undo_icon(app: &mut App, ctx: &egui::Context) -> Option<(egui::Rect, bool, bool)> {
    let mut out = ctx.run_ui(egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
        time: Some(test_time()),
        ..Default::default()
    }, |ui| app.ui_root(ui));
    let tree = out.platform_output.accesskit_update.take().expect("accessibility enabled");
    let mut it = tree.nodes.iter().filter(|(_, n)| {
        n.role() == egui::accesskit::Role::Button && n.label() == Some("Undo")
    });
    let r = it.next().map(|(_, n)| {
        let b = n.bounds().expect("Undo bounds");
        let rect = egui::Rect::from_min_max(
            egui::pos2(b.x0 as f32, b.y0 as f32), egui::pos2(b.x1 as f32, b.y1 as f32),
        );
        let vector = out.shapes.iter().any(|cs| {
            matches!(&cs.shape, egui::epaint::Shape::LineSegment { points, .. }
                     if points.iter().all(|p| rect.contains(*p)))
        });
        (rect, n.is_disabled(), vector)
    });
    assert!(it.next().is_none(), "one accessible Undo button");
    out.textures_delta.clear();
    r
}

fn v1115_click(app: &mut App, ctx: &egui::Context, p: egui::Pos2, b: egui::PointerButton) {
    frame(app, ctx, vec![moved(p)]);
    frame(app, ctx, vec![moved(p), btn(p, b, true)]);
    frame(app, ctx, vec![btn(p, b, false)]);
}

/// A clip on the arranger committed as ONE history step.
fn v1115_add_clip(app: &mut App, ctx: &egui::Context) {
    let a = app.assets.len() as u32;
    app.assets.push(crate::assets::Asset::audio(
        a, "undo-test".into(), std::path::PathBuf::new(), vec![0.25; 96_000].into(), false,
    ));
    app.arr.insert(0, 0, Clip::new(a, 0));
    frame_keys(app, ctx, vec![]);
    frame_keys(app, ctx, vec![]);
}

#[test]
fn v1115_undo_icon_disabled_on_an_empty_stack_and_inert() {
    let (mut app, ctx) = v1115_app("v1115-empty");
    assert_eq!(app.hist.undo_len(), 0, "fixture: nothing to undo");
    let (r, disabled, vector) = v1115_undo_icon(&mut app, &ctx).expect("Undo icon enabled");
    assert!((r.width() - r.height()).abs() < 0.1 && vector, "square vector icon: {r:?}");
    assert!(disabled, "no history: the icon is unavailable");
    let status = app.status.clone();
    v1115_click(&mut app, &ctx, r.center(), egui::PointerButton::Primary);
    assert_eq!(app.status, status, "a disabled click does nothing: {}", app.status);
    assert_eq!(app.hist.undo_len(), 0);
}

#[test]
fn v1115_undo_icon_reverses_the_latest_project_edit() {
    let (mut app, ctx) = v1115_app("v1115-run");
    v1115_add_clip(&mut app, &ctx);
    assert_eq!(n_clips(&app), 1);
    let (r, disabled, _) = v1115_undo_icon(&mut app, &ctx).expect("Undo icon");
    assert!(!disabled, "an edit is on the stack: available");
    v1115_click(&mut app, &ctx, r.center(), egui::PointerButton::Primary);
    assert_eq!(n_clips(&app), 0, "the click undid the edit: {}", app.status);
    assert!(app.status.starts_with("undo"), "same echo as Ctrl+Z: {}", app.status);
    let (_, disabled, _) = v1115_undo_icon(&mut app, &ctx).expect("Undo icon");
    assert!(disabled, "stack drained: unavailable again");
    assert!(app.hist.redo_len() >= 1, "redo is available after the icon undo");
}

#[test]
fn v1115_undo_icon_hover_names_the_live_binding() {
    let (mut app, ctx) = v1115_app("v1115-hover");
    v1115_add_clip(&mut app, &ctx);
    app.short_keys[MidiAction::idx(MidiAction::Undo)] = Some(egui::Key::U);
    let (r, _, _) = v1115_undo_icon(&mut app, &ctx).expect("Undo icon");
    let tips = hover_until_tip(&mut app, &ctx, r.center(), &["latest project edit"]);
    assert!(tips.iter().any(|s| s.contains("key: Ctrl+U")), "live binding in hover: {tips:?}");
}

#[test]
fn v1115_undo_picker_hides_the_icon_but_not_the_command() {
    use egui::PointerButton::{Primary, Secondary};
    let (mut app, ctx) = v1115_app("v1115-picker");
    v1115_add_clip(&mut app, &ctx);
    let (r, _, _) = v1115_undo_icon(&mut app, &ctx).expect("Undo icon");
    v1115_click(&mut app, &ctx, r.center(), Secondary);
    frame(&mut app, &ctx, vec![]);
    let row = painted_text_rect(&ctx, &mut app, "Undo").expect("checklist row for Undo");
    v1115_click(&mut app, &ctx, row.center(), Primary);
    assert!(v1115_undo_icon(&mut app, &ctx).is_none(), "Undo hidden");
    assert_eq!(n_clips(&app), 1, "neither RMB nor the checkbox undoes");
    assert!(app.status.contains("Undo hidden"), "visibility echo: {:?}", app.status);
    // Split stays independently visible; the original key route is intact.
    frame_keys(&mut app, &ctx, v650_cmd_z(false));
    assert_eq!(n_clips(&app), 0, "Ctrl+Z still undoes while hidden: {}", app.status);
}

#[test]
fn v1115_undo_icon_never_steps_the_rolls_own_stack() {
    // A project edit on the stack AND a roll with its own history: the icon
    // is the PROJECT command, so only the project stack moves.
    let (mut app, ctx) = v1115_app("v1115-roll");
    v1115_add_clip(&mut app, &ctx);
    let mut roll = v166_roll_rig();
    roll.hist.commit(roll.pat.clone());
    roll.hist.commit(roll.pat.clone());
    app.piano_roll = Some(Box::new(roll));
    for w in 0..win_count(&app) {
        set_visible(&mut app, w, false);
    }
    frame_keys(&mut app, &ctx, vec![]);
    let roll_before = app.piano_roll.as_ref().unwrap().hist.undo_len();
    let proj_before = app.hist.undo_len();
    assert!(roll_before >= 1 && proj_before >= 1, "fixture: both stacks populated");
    let (r, disabled, _) = v1115_undo_icon(&mut app, &ctx).expect("Undo icon");
    assert!(!disabled);
    v1115_click(&mut app, &ctx, r.center(), egui::PointerButton::Primary);
    assert_eq!(n_clips(&app), 0, "project edit undone: {}", app.status);
    assert_eq!(app.hist.undo_len(), proj_before - 1);
    assert_eq!(app.piano_roll.as_ref().unwrap().hist.undo_len(), roll_before,
               "the roll's own undo stack is untouched");
}

#[test]
fn v1115_undo_icon_is_opt_in_and_the_picker_enables_it() {
    use egui::PointerButton::Primary;
    let mut app = headless_app("v1115-optin");
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    clear_canvas(&mut app);
    frame_keys(&mut app, &ctx, vec![]);
    frame_keys(&mut app, &ctx, vec![]);
    assert!(v1115_undo_icon(&mut app, &ctx).is_none(), "hidden until enabled");
    let tools = painted_text_rect(&ctx, &mut app, "Tools").expect("Tools opener");
    v1115_click(&mut app, &ctx, tools.center(), Primary);
    frame(&mut app, &ctx, vec![]);
    let row = painted_text_rect(&ctx, &mut app, "Undo").expect("Undo checklist row");
    v1115_click(&mut app, &ctx, row.center(), Primary);
    assert!(v1115_undo_icon(&mut app, &ctx).is_some(), "checkbox shows Undo: {}", app.status);
    assert!(app.status.contains("Undo shown"), "echo: {}", app.status);
}
