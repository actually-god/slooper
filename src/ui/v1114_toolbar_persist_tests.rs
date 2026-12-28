// v1114 (card t_0bd59dcb): the arranger toolbar's icon visibility is a user
// setting - it must survive a restart (including all-hidden), older configs
// get the initial defaults, and unknown IDs are ignored.

/// Boot a fresh App on the SAME sandbox the previous one saved into (the
/// v35 restart idiom): fresh egui context, config re-read from disk.
fn v1114_restart(app: App) -> (App, egui::Context) {
    drop(app);
    let mut app = App::new(Backend::start());
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    frame(&mut app, &ctx, vec![]);
    (app, ctx)
}

#[test]
fn v1114_toolbar_visibility_config_serde_contract() {
    // Older config (no key at all) = the initial defaults (empty overrides).
    let c: Config = serde_json::from_str("{}").unwrap();
    assert!(c.main_toolbar_visibility.is_empty(), "missing key = defaults");
    // Round trip, keyed by the stable registry ID.
    let c: Config = serde_json::from_str(r#"{"main_toolbar_visibility":{"split":false}}"#).unwrap();
    assert_eq!(c.main_toolbar_visibility.get("split"), Some(&false));
    let tree = serde_json::to_value(&c).unwrap();
    assert_eq!(tree["main_toolbar_visibility"]["split"], false);
    // Toolbar IDs live in their own key, never in another preference's storage.
    for (k, v) in tree.as_object().unwrap() {
        if k != "main_toolbar_visibility" {
            assert!(!v.to_string().contains("\"split\""), "{k} must not carry toolbar IDs");
        }
    }
    // Default writes the (empty) home, so a fresh save carries the key.
    assert!(serde_json::to_value(Config::default()).unwrap()["main_toolbar_visibility"]
        .as_object()
        .is_some_and(|m| m.is_empty()));
    // Unknown IDs and default-valued entries never survive the sanitizer.
    let mut raw = std::collections::BTreeMap::new();
    raw.insert("split".to_string(), true); // == default: not an override
    raw.insert("future-tool".to_string(), false); // unknown ID
    assert!(main_toolbar::sanitize(&raw).is_empty());
    raw.insert("split".to_string(), false);
    let kept = main_toolbar::sanitize(&raw);
    assert_eq!(kept.len(), 1);
    assert_eq!(kept.get("split"), Some(&false));
}

#[test]
fn v1114_toolbar_all_hidden_survives_restart() {
    use egui::PointerButton::{Primary, Secondary};
    let (mut app, ctx) = v1101_toolbar_app("v1114-restart");
    let (r, _, _) = v1101_split_icon(&mut app, &ctx, 1440.0).expect("Split visible by default");
    v1101_toolbar_click(&mut app, &ctx, r.center(), Secondary);
    frame(&mut app, &ctx, vec![]);
    let row = painted_text_rect(&ctx, &mut app, "Split").expect("checklist row");
    v1101_toolbar_click(&mut app, &ctx, row.center(), Primary);
    assert!(v1101_split_icon(&mut app, &ctx, 1440.0).is_none(), "hidden live");
    // The toggle itself persisted (no separate save step).
    assert_eq!(Config::load().main_toolbar_visibility.get("split"), Some(&false));

    // Restart: all-hidden stays all-hidden, and right-click still opens the picker.
    let (mut app2, ctx2) = v1114_restart(app);
    assert!(v1101_split_icon(&mut app2, &ctx2, 1440.0).is_none(), "all-hidden survives restart");
    open_arranger_tool_picker(&mut app2, &ctx2);
    let row = painted_text_rect(&ctx2, &mut app2, "Split").expect("picker lists the hidden tool");
    v1101_toolbar_click(&mut app2, &ctx2, row.center(), Primary);
    assert!(v1101_split_icon(&mut app2, &ctx2, 1440.0).is_some(), "re-shown after restart");

    // Showing again persists too (back to the default = sparse/empty map).
    assert!(Config::load().main_toolbar_visibility.is_empty(), "default choice is not stored");
    let (mut app3, ctx3) = v1114_restart(app2);
    assert!(v1101_split_icon(&mut app3, &ctx3, 1440.0).is_some(), "shown choice survives restart");
}

#[test]
fn v1114_toolbar_old_and_unknown_config_load_safely() {
    let (app, _ctx) = v1101_toolbar_app("v1114-old");
    // OLDER config: the key is absent from config.json entirely.
    app.save_config();
    let mut tree: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(Config::path()).unwrap()).unwrap();
    tree.as_object_mut().unwrap().remove("main_toolbar_visibility");
    std::fs::write(Config::path(), tree.to_string()).unwrap();
    let (mut app2, ctx2) = v1114_restart(app);
    assert!(v1101_split_icon(&mut app2, &ctx2, 1440.0).is_some(), "old config = initial defaults");

    // UNKNOWN IDs next to a known one: ignored, known one still honoured,
    // and the next save drops the stranger instead of re-writing it.
    let mut cfg = Config::load();
    cfg.main_toolbar_visibility.insert("future-tool".into(), false);
    cfg.main_toolbar_visibility.insert("split".into(), false);
    cfg.save().unwrap();
    let (mut app3, ctx3) = v1114_restart(app2);
    assert!(v1101_split_icon(&mut app3, &ctx3, 1440.0).is_none(), "known ID honoured");
    assert!(!app3.main_toolbar_visibility.contains_key("future-tool"), "unknown ID ignored");
    app3.save_config();
    let saved = Config::load().main_toolbar_visibility;
    assert_eq!(saved.keys().map(String::as_str).collect::<Vec<_>>(), vec!["split"]);
}

#[test]
fn v1114_toolbar_visibility_is_separate_from_sample_header_prefs() {
    // Stable registry IDs live in their own Config key, never inside another
    // preference's storage.
    let tree = serde_json::to_value(Config::default()).unwrap();
    let obj = tree.as_object().unwrap();
    assert!(obj.contains_key("main_toolbar_visibility"));
    for (k, v) in obj {
        if k != "main_toolbar_visibility" {
            assert!(!v.to_string().contains("\"split\""), "{k} must not carry toolbar IDs");
        }
    }
}
