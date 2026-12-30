use super::tests::{frame_keys, headless_app};
use super::*;
use egui::Key;

fn tap(app: &mut App, ctx: &egui::Context, key: Key) {
    frame_keys(app, ctx, [true, false].map(|pressed| egui::Event::Key {
        key, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE,
    }).into());
}

#[test]
fn v1192_key_learn_rejects_reserved_f9() {
    let mut app = headless_app("v1192-learn");
    let ctx = egui::Context::default();
    let slot = MidiAction::idx(MidiAction::ToggleSnap);
    frame_keys(&mut app, &ctx, vec![]);
    app.arm_key_slot(slot);
    tap(&mut app, &ctx, Key::F7);
    assert_eq!(app.short_keys[slot], Some(KeyBind::bare(Key::F7)));
    let before = effective_view(mixer_edge_class(&app), &app.mixer_view);

    app.arm_key_slot(slot);
    tap(&mut app, &ctx, Key::F9);
    assert!(app.status.contains("F9 is reserved for mixer layout"), "{}", app.status);
    assert_eq!(app.learning_slot, Some(slot), "leave the slot listening");
    assert_eq!(app.short_keys[slot], Some(KeyBind::bare(Key::F7)), "keep the previous shortcut");
    assert_eq!(Config::load().shortcuts[slot].as_deref(), Some("F7"));
    assert_eq!(effective_view(mixer_edge_class(&app), &app.mixer_view), before);

    tap(&mut app, &ctx, Key::F8);
    assert_eq!(app.learning_slot, None);
    assert_eq!(app.short_keys[slot], Some(KeyBind::bare(Key::F8)));
}

#[test]
fn v1192_legacy_f9_loads_unbound_after_slot_migration() {
    drop(headless_app("v1192-legacy"));
    let mut cfg = Config::load();
    cfg.shortcuts = vec![None; 152];
    cfg.shortcuts[138] = Some("F9".into()); // go to start, once Home by default
    cfg.shortcuts[139] = Some("F8".into()); // go to end
    cfg.save().expect("write the legacy shortcut table");

    let app = App::new(Backend::start());
    let start = MidiAction::idx(MidiAction::GotoStart);
    let end = MidiAction::idx(MidiAction::GotoEnd);
    assert_eq!(app.short_keys[start], None, "an old F9 is unbound, not reset to Home");
    assert_eq!(app.short_keys[end], Some(KeyBind::bare(Key::F8)), "valid neighbor survives the remap");
    assert_eq!(app.short_keys[MidiAction::idx(MidiAction::RecSelected)], Some(KeyBind::bare(Key::R)));

    app.save_config();
    assert_eq!(Config::load().shortcuts[start].as_deref(), Some(SHORTCUT_UNBOUND));
}

#[test]
fn v1192_fixed_f9_coexists_with_rebindable_mixer_action() {
    let mut app = headless_app("v1192-mixer");
    let ctx = egui::Context::default();
    frame_keys(&mut app, &ctx, vec![]);
    let slot = MidiAction::idx(MidiAction::ToggleMixPage);
    app.arm_key_slot(slot);
    tap(&mut app, &ctx, Key::F8);
    assert_eq!(app.short_keys[slot], Some(KeyBind::bare(Key::F8)));

    let before = effective_view(mixer_edge_class(&app), &app.mixer_view);
    tap(&mut app, &ctx, Key::F9);
    assert_ne!(effective_view(mixer_edge_class(&app), &app.mixer_view), before);
    tap(&mut app, &ctx, Key::F8);
    assert_eq!(effective_view(mixer_edge_class(&app), &app.mixer_view), before);
}
