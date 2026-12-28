//! F7: automatic Linear is visible but is not a committed curve choice.
use super::tests::{frame, v1105_selected_sample, v1142_click, v1142_hit};

#[test]
fn v1166_envelope_curve_distinguishes_auto_on_both_surfaces() {
    const AUTO: &str = "curve: linear (auto)";
    const EXPLICIT: &str = "curve: linear";
    let (mut app, ctx, _, key) = v1105_selected_sample("v1166-env-curve");
    app.sample_header_tools.insert("envelope_curve".into());
    frame(&mut app, &ctx, vec![]);

    let before = app.status.clone();
    v1142_click(&mut app, &ctx, AUTO);
    let (_, option) = v1142_hit(&mut app, &ctx, "linear", true);
    assert_eq!(ctx.layer_id_at(option).unwrap().order, egui::Order::Foreground);
    assert!(!app.sample_edits.contains_key(&key), "opening the picker cannot store the fallback");
    assert_eq!(app.status, before, "opening the picker cannot echo an edit");
    v1142_click(&mut app, &ctx, "linear");
    assert_eq!(app.sample_edits[&key].env_curve, Some(0));
    let from_header = app.status.clone();
    assert!(from_header.ends_with("env curve \u{b7} linear"), "{from_header}");
    let (_, header) = v1142_hit(&mut app, &ctx, EXPLICIT, true);

    v1142_click(&mut app, &ctx, "Edit sample");
    assert_eq!(app.sample_edit_win.as_deref(), Some(key.as_str()));
    let (_, editor) = v1142_hit(&mut app, &ctx, EXPLICIT, true);
    assert_ne!(editor, header, "the editor paints the explicit header choice too");
    assert_eq!(ctx.layer_id_at(editor).unwrap().order, egui::Order::Middle);

    v1142_click(&mut app, &ctx, "auto");
    assert!(!app.sample_edits.contains_key(&key), "reset returns to the original unset state");
    let from_reset = app.status.clone();
    assert!(from_reset.ends_with("env curve \u{b7} auto"), "{from_reset}");
    v1142_click(&mut app, &ctx, AUTO);
    assert!(!app.sample_edits.contains_key(&key), "editor opening also leaves the curve unset");
    assert_eq!(app.status, from_reset);
    v1142_click(&mut app, &ctx, "linear");
    assert_eq!(app.sample_edits[&key].env_curve, Some(0));
    assert_eq!(app.status, from_header, "both surfaces echo the same saved choice");
    let (_, editor) = v1142_hit(&mut app, &ctx, EXPLICIT, true);
    assert_eq!(ctx.layer_id_at(editor).unwrap().order, egui::Order::Middle);
    app.sample_edit_win = None;
    frame(&mut app, &ctx, vec![]);
    assert_eq!(v1142_hit(&mut app, &ctx, EXPLICIT, true).1, header);
}
